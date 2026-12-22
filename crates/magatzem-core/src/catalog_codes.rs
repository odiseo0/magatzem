//! Pure catalog SKU, EAN-13 internal barcode, and hierarchical location code generators.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use crate::types::LocationType;

/// Minimal projection required to build location trees, breadcrumbs, and hierarchical codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationHierarchyNode {
    pub id: Uuid,
    pub parent_id: Option<Uuid>,
    pub name: String,
    pub code: String,
    pub location_type: LocationType,
}

/// Maps Latin accented characters to uppercase ASCII alphanumeric characters.
fn normalize_ascii_token(raw: &str, max_len: usize) -> String {
    let mut out = String::with_capacity(max_len);
    for ch in raw.chars() {
        let mapped = match ch {
            'a'..='z' | 'A'..='Z' | '0'..='9' => ch.to_ascii_uppercase(),
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'Á' | 'À' | 'Ä' | 'Â' | 'Ã' => 'A',
            'é' | 'è' | 'ë' | 'ê' | 'É' | 'È' | 'Ë' | 'Ê' => 'E',
            'í' | 'ì' | 'ï' | 'î' | 'Í' | 'Ì' | 'Ï' | 'Î' => 'I',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'Ó' | 'Ò' | 'Ö' | 'Ô' | 'Õ' => 'O',
            'ú' | 'ù' | 'ü' | 'û' | 'Ú' | 'Ù' | 'Ü' | 'Û' => 'U',
            'ñ' | 'Ñ' => 'N',
            'ç' | 'Ç' => 'C',
            _ => continue,
        };
        out.push(mapped);
        if out.len() >= max_len {
            break;
        }
    }
    out
}

/// Generates a readable unique item SKU (`<CAT3>-<NAME4>-<NN>`) avoiding case-insensitive collisions.
#[must_use]
pub fn generate_item_sku(name: &str, category: &str, existing_skus: &[&str]) -> String {
    let cat_part = {
        let norm = normalize_ascii_token(category, 3);
        if norm.is_empty() {
            "GEN".to_string()
        } else {
            norm
        }
    };
    let name_part = {
        let norm = normalize_ascii_token(name, 4);
        if norm.is_empty() {
            "ART".to_string()
        } else {
            norm
        }
    };
    let taken: HashSet<String> = existing_skus
        .iter()
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();

    for seq in 1u32..=9999 {
        let candidate = format!("{cat_part}-{name_part}-{seq:02}");
        if candidate.len() <= 64 && !taken.contains(&candidate) {
            return candidate;
        }
    }
    let fallback = format!("{cat_part}-{name_part}-9999");
    fallback.chars().take(64).collect()
}

/// Computes the EAN-13 check digit for a 12-digit numeric string.
#[must_use]
pub fn ean13_check_digit(first_twelve: &str) -> u8 {
    let sum: u32 = first_twelve
        .bytes()
        .take(12)
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b.saturating_sub(b'0'));
            if i % 2 == 0 { d } else { d * 3 }
        })
        .sum();
    let rem = sum % 10;
    if rem == 0 { 0 } else { 10 - rem as u8 }
}

/// Generates a valid internal EAN-13 barcode (`"20"` prefix + 10 digits + check digit),
/// bumping numerically if it collides with any entry in `existing_barcodes`.
#[must_use]
pub fn generate_internal_barcode(seed: Uuid, existing_barcodes: &[&str]) -> String {
    let taken: HashSet<&str> = existing_barcodes
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let raw_bytes = seed.as_bytes();
    let mut num: u64 = 0;
    for b in &raw_bytes[8..16] {
        num = num.wrapping_shl(8) | u64::from(*b);
    }
    let mut seq = num % 10_000_000_000;
    for _ in 0..10_000 {
        let body = format!("20{seq:010}");
        let check = ean13_check_digit(&body);
        let candidate = format!("{body}{check}");
        if !taken.contains(candidate.as_str()) {
            return candidate;
        }
        seq = (seq + 1) % 10_000_000_000;
    }
    let body = format!("20{seq:010}");
    let check = ean13_check_digit(&body);
    format!("{body}{check}")
}

/// Short uppercase prefix for each spatial location type.
#[must_use]
pub const fn location_type_prefix(loc_type: LocationType) -> &'static str {
    match loc_type {
        LocationType::Warehouse => "ALM",
        LocationType::Zone => "Z",
        LocationType::Aisle => "P",
        LocationType::Rack => "E",
        LocationType::Level => "N",
        LocationType::Position => "POS",
        LocationType::Bin => "C",
    }
}

/// Default next level when creating a child under `parent_type`.
#[must_use]
pub const fn suggested_child_location_type(parent_type: Option<LocationType>) -> LocationType {
    match parent_type {
        None => LocationType::Warehouse,
        Some(LocationType::Warehouse | LocationType::Zone) => LocationType::Aisle,
        Some(LocationType::Aisle) => LocationType::Rack,
        Some(LocationType::Rack) => LocationType::Level,
        Some(LocationType::Level) => LocationType::Position,
        Some(LocationType::Position | LocationType::Bin) => LocationType::Bin,
    }
}

fn extract_trailing_number(name: &str) -> Option<u32> {
    let mut digits_rev = Vec::new();
    let mut found = false;
    for ch in name.chars().rev() {
        if ch.is_ascii_digit() {
            found = true;
            digits_rev.push(ch);
        } else if found {
            break;
        }
    }
    if digits_rev.is_empty() {
        return None;
    }
    digits_rev.reverse();
    let s: String = digits_rev.into_iter().collect();
    s.parse::<u32>().ok()
}

const LOCATION_CODE_MAX_BYTES: usize = 64;

fn is_location_type_stopword(token: &str) -> bool {
    matches!(
        token,
        "ALMACEN" | "BODEGA" | "WAREHOUSE" | "ZONA" | "ZONE" | "AREA"
    )
}

fn location_name_suffix_token(name: &str) -> String {
    let mut first_non_empty: Option<String> = None;
    for word in name.split(|c: char| !c.is_alphanumeric()) {
        let full = normalize_ascii_token(word, 32);
        if full.is_empty() {
            continue;
        }
        if first_non_empty.is_none() {
            first_non_empty = Some(full.chars().take(3).collect());
        }
        if !is_location_type_stopword(&full) {
            return full.chars().take(3).collect();
        }
    }
    first_non_empty.unwrap_or_default()
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while !s.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    s[..end].to_string()
}

/// Validates and normalizes an optional decimal monetary string (`NUMERIC(12,2)`) without `f64`.
///
/// Accepts `.` or `,` as decimal separator, rejects signs, exponents, trailing dots (`"12."`),
/// `> 2` fractional digits, `> 10` integer digits, and `"0.00"` when `positive_only` is `true`.
/// Returns `Ok(None)` for empty/whitespace-only input, or `Ok(Some("12.50"))`.
pub fn normalize_decimal_money(
    raw: &str,
    field: &str,
    positive_only: bool,
) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let normalized = trimmed.replace(',', ".");
    if normalized.contains(['+', '-', 'e', 'E']) || normalized.chars().any(char::is_whitespace) {
        return Err(format!(
            "El {field} «{trimmed}» debe ser un decimal no negativo con máximo 2 decimales (ej. 12.50)."
        ));
    }
    let (int_raw, frac_raw) = match normalized.split_once('.') {
        Some((i, f)) => {
            if f.contains('.') {
                return Err(format!(
                    "El {field} «{trimmed}» no puede tener más de un separador decimal."
                ));
            }
            if f.is_empty() {
                return Err(format!(
                    "El {field} «{trimmed}» no puede terminar en punto decimal (ej. 12.50)."
                ));
            }
            (i, f)
        }
        None => (normalized.as_str(), ""),
    };
    if int_raw.is_empty()
        || !int_raw.bytes().all(|b| b.is_ascii_digit())
        || !frac_raw.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(format!(
            "El {field} «{trimmed}» debe ser un número decimal válido (ej. 12.50)."
        ));
    }
    if frac_raw.len() > 2 {
        return Err(format!(
            "El {field} «{trimmed}» admite como máximo 2 decimales (ej. 12.50)."
        ));
    }
    let int_trimmed = int_raw.trim_start_matches('0');
    let int_part = if int_trimmed.is_empty() {
        "0"
    } else {
        int_trimmed
    };
    if int_part.len() > 10 {
        return Err(format!(
            "El {field} «{trimmed}» excede el máximo permitido (9999999999.99)."
        ));
    }
    let frac_part = match frac_raw.len() {
        0 => "00".to_string(),
        1 => format!("{frac_raw}0"),
        _ => frac_raw.to_string(),
    };
    let canonical = format!("{int_part}.{frac_part}");
    if positive_only && canonical == "0.00" {
        return Err(format!("El {field} debe ser mayor que 0.00."));
    }
    Ok(Some(canonical))
}

/// Suggests a hierarchical warehouse location code (e.g. `Almacén -> Pasillo 3 -> Estante 6 -> Nivel 3`
/// produces `P03-E06-N03`).
#[must_use]
pub fn suggest_location_code(
    parent_id: Option<Uuid>,
    location_type: LocationType,
    name: &str,
    existing: &[LocationHierarchyNode],
) -> String {
    let by_id = build_location_index(existing);
    let parent = parent_id.and_then(|pid| by_id.get(&pid).copied());

    let sibling_count = existing
        .iter()
        .filter(|n| n.parent_id == parent_id && n.location_type == location_type)
        .count();

    let warehouse_count = existing
        .iter()
        .filter(|n| n.location_type == LocationType::Warehouse)
        .count();

    let segment = if let Some(num) = extract_trailing_number(name) {
        format!("{}{num:02}", location_type_prefix(location_type))
    } else if matches!(location_type, LocationType::Warehouse | LocationType::Zone) {
        let letters = location_name_suffix_token(name);
        if letters.is_empty() {
            format!("{}{:02}", location_type_prefix(location_type), sibling_count + 1)
        } else {
            format!("{}-{letters}", location_type_prefix(location_type))
        }
    } else {
        format!("{}{:02}", location_type_prefix(location_type), sibling_count + 1)
    };

    let raw_base = match parent {
        Some(p) if p.location_type != LocationType::Warehouse || warehouse_count > 1 => {
            let p_code = p.code.trim();
            if p_code.is_empty() {
                segment
            } else {
                format!("{p_code}-{segment}")
            }
        }
        _ => segment,
    };

    let base = truncate_utf8_bytes(&raw_base, LOCATION_CODE_MAX_BYTES);
    let taken: HashSet<String> = existing
        .iter()
        .map(|n| n.code.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();

    if !taken.contains(&base.to_ascii_uppercase()) {
        return base;
    }

    for suffix in 2u32..=999 {
        let tail = format!("-{suffix:02}");
        let max_head = LOCATION_CODE_MAX_BYTES.saturating_sub(tail.len());
        let head = truncate_utf8_bytes(&base, max_head);
        let candidate = format!("{head}{tail}");
        if !taken.contains(&candidate.to_ascii_uppercase()) {
            return candidate;
        }
    }
    base
}

/// Orders locations in cycle-safe DFS pre-order returning `(item, depth)`.
/// Orphan nodes whose `parent_id` is absent from `items` are attached at depth `0`.
pub fn sort_locations_as_tree<T, FI, FP, FC, FN>(
    items: Vec<T>,
    id_fn: FI,
    parent_fn: FP,
    code_fn: FC,
    name_fn: FN,
) -> Vec<(T, usize)>
where
    FI: Fn(&T) -> Uuid,
    FP: Fn(&T) -> Option<Uuid>,
    FC: Fn(&T) -> &str,
    FN: Fn(&T) -> &str,
{
    let n = items.len();
    let id_to_idx: HashMap<Uuid, usize> = items
        .iter()
        .enumerate()
        .map(|(idx, item)| (id_fn(item), idx))
        .collect();

    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (idx, item) in items.iter().enumerate() {
        let parent_idx = parent_fn(item)
            .and_then(|pid| id_to_idx.get(&pid).copied())
            .filter(|p_idx| *p_idx != idx);
        children.entry(parent_idx).or_default().push(idx);
    }
    for group in children.values_mut() {
        group.sort_by(|&a, &b| {
            let ca = code_fn(&items[a]).to_ascii_lowercase();
            let cb = code_fn(&items[b]).to_ascii_lowercase();
            ca.cmp(&cb).then_with(|| {
                name_fn(&items[a])
                    .to_ascii_lowercase()
                    .cmp(&name_fn(&items[b]).to_ascii_lowercase())
            })
        });
    }

    let mut ordered_indices: Vec<(usize, usize)> = Vec::with_capacity(n);
    let mut visited = vec![false; n];
    let mut stack: Vec<(usize, usize)> = Vec::new();

    if let Some(roots) = children.get(&None) {
        for &r in roots.iter().rev() {
            stack.push((r, 0));
        }
    }
    while let Some((idx, depth)) = stack.pop() {
        if visited[idx] {
            continue;
        }
        visited[idx] = true;
        ordered_indices.push((idx, depth));
        if let Some(kids) = children.get(&Some(idx)) {
            for &kid in kids.iter().rev() {
                if !visited[kid] {
                    stack.push((kid, depth.saturating_add(1)));
                }
            }
        }
    }

    // Attach any remaining disconnected cycle nodes at depth 0.
    for (idx, seen) in visited.iter_mut().enumerate().take(n) {
        if !*seen {
            *seen = true;
            ordered_indices.push((idx, 0));
        }
    }

    let mut slots: Vec<Option<T>> = items.into_iter().map(Some).collect();
    ordered_indices
        .into_iter()
        .filter_map(|(idx, depth)| slots[idx].take().map(|item| (item, depth)))
        .collect()
}

/// Builds an `O(N)` lookup index for repeated breadcrumb formatting.
#[must_use]
pub fn build_location_index(
    nodes: &[LocationHierarchyNode],
) -> HashMap<Uuid, &LocationHierarchyNode> {
    nodes.iter().map(|n| (n.id, n)).collect()
}

/// Formats a cycle-safe hierarchy breadcrumb using a prebuilt index (`O(depth)`).
#[must_use]
pub fn format_location_breadcrumb_with_index(
    id: Uuid,
    by_id: &HashMap<Uuid, &LocationHierarchyNode>,
) -> String {
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = Some(id);
    while let Some(cur_id) = cursor {
        if !seen.insert(cur_id) {
            break;
        }
        let Some(node) = by_id.get(&cur_id).copied() else {
            break;
        };
        parts.push(node.name.trim().to_string());
        cursor = node.parent_id;
    }
    parts.reverse();
    parts.join(" › ")
}

/// Formats a cycle-safe hierarchy breadcrumb (`"Almacén › Pasillo 3 › Estante 6"`).
#[must_use]
pub fn format_location_breadcrumb(id: Uuid, nodes: &[LocationHierarchyNode]) -> String {
    let by_id = build_location_index(nodes);
    format_location_breadcrumb_with_index(id, &by_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_item_sku_normalizes_latin_and_deduplicates() {
        let first = generate_item_sku("Jeringuilla estérea", "Farmacía", &[]);
        assert_eq!(first, "FAR-JERI-01");
        let second = generate_item_sku("Jeringuilla estérea", "Farmacía", &["far-jeri-01"]);
        assert_eq!(second, "FAR-JERI-02");
        let fallback = generate_item_sku("   ", "!!!", &[]);
        assert_eq!(fallback, "GEN-ART-01");
    }

    #[test]
    fn generate_internal_barcode_is_valid_ean13_and_avoids_collisions() {
        let seed = Uuid::from_u128(0x0194_0000_0000_7000_8000_0000_0000_0042);
        let bc1 = generate_internal_barcode(seed, &[]);
        assert_eq!(bc1.len(), 13);
        assert!(bc1.starts_with("20"));
        assert_eq!(
            ean13_check_digit(&bc1[..12]),
            bc1.as_bytes()[12] - b'0'
        );

        let bc2 = generate_internal_barcode(seed, &[bc1.as_str()]);
        assert_ne!(bc1, bc2);
        assert_eq!(bc2.len(), 13);
        assert_eq!(
            ean13_check_digit(&bc2[..12]),
            bc2.as_bytes()[12] - b'0'
        );
    }

    #[test]
    fn suggest_location_code_builds_p03_e06_n03_hierarchy() {
        let wh_id = Uuid::now_v7();
        let aisle_id = Uuid::now_v7();
        let rack_id = Uuid::now_v7();
        let level_id = Uuid::now_v7();

        let wh = LocationHierarchyNode {
            id: wh_id,
            parent_id: None,
            name: "Almacén Central".to_string(),
            code: "ALM-CEN".to_string(),
            location_type: LocationType::Warehouse,
        };
        assert_eq!(
            suggest_location_code(None, LocationType::Warehouse, "Almacén Central", &[]),
            "ALM-CEN"
        );
        assert_eq!(
            suggest_location_code(None, LocationType::Zone, "Zona Norte", &[]),
            "Z-NOR"
        );
        assert_eq!(
            suggest_location_code(None, LocationType::Warehouse, "Almacén", &[]),
            "ALM-ALM"
        );

        let aisle_code = suggest_location_code(
            Some(wh_id),
            LocationType::Aisle,
            "Pasillo 3",
            std::slice::from_ref(&wh),
        );
        assert_eq!(aisle_code, "P03");

        let aisle = LocationHierarchyNode {
            id: aisle_id,
            parent_id: Some(wh_id),
            name: "Pasillo 3".to_string(),
            code: aisle_code,
            location_type: LocationType::Aisle,
        };
        let rack_code = suggest_location_code(
            Some(aisle_id),
            LocationType::Rack,
            "Estante 6",
            &[wh.clone(), aisle.clone()],
        );
        assert_eq!(rack_code, "P03-E06");

        let rack = LocationHierarchyNode {
            id: rack_id,
            parent_id: Some(aisle_id),
            name: "Estante 6".to_string(),
            code: rack_code,
            location_type: LocationType::Rack,
        };
        let level_code = suggest_location_code(
            Some(rack_id),
            LocationType::Level,
            "Nivel 3",
            &[wh.clone(), aisle.clone(), rack.clone()],
        );
        assert_eq!(level_code, "P03-E06-N03");

        let level = LocationHierarchyNode {
            id: level_id,
            parent_id: Some(rack_id),
            name: "Nivel 3".to_string(),
            code: level_code,
            location_type: LocationType::Level,
        };
        let pos_code = suggest_location_code(
            Some(level_id),
            LocationType::Position,
            "Posición 2",
            &[wh.clone(), aisle.clone(), rack.clone(), level.clone()],
        );
        assert_eq!(pos_code, "P03-E06-N03-POS02");

        assert_eq!(
            format_location_breadcrumb(level_id, &[wh, aisle, rack, level]),
            "Almacén Central › Pasillo 3 › Estante 6 › Nivel 3"
        );
    }

    #[test]
    fn suggest_location_code_handles_zero_multi_warehouse_collisions_and_truncation() {
        let wh1 = LocationHierarchyNode {
            id: Uuid::now_v7(),
            parent_id: None,
            name: "Almacén Central".to_string(),
            code: "ALM-CEN".to_string(),
            location_type: LocationType::Warehouse,
        };
        let wh2 = LocationHierarchyNode {
            id: Uuid::now_v7(),
            parent_id: None,
            name: "Almacén Norte".to_string(),
            code: "ALM-NOR".to_string(),
            location_type: LocationType::Warehouse,
        };

        // Zero index is preserved (e.g. Nivel 0 -> N00).
        let level_zero = suggest_location_code(None, LocationType::Level, "Nivel 0", &[]);
        assert_eq!(level_zero, "N00");

        // Multi-warehouse prefixes aisle code with warehouse code to avoid P01 collision.
        let aisle_norte = suggest_location_code(
            Some(wh2.id),
            LocationType::Aisle,
            "Pasillo 1",
            &[wh1.clone(), wh2.clone()],
        );
        assert_eq!(aisle_norte, "ALM-NOR-P01");

        // Collision preserves explicit number via -02 suffix instead of overwriting to N02.
        let rack_id = Uuid::now_v7();
        let rack = LocationHierarchyNode {
            id: rack_id,
            parent_id: Some(wh1.id),
            name: "Estante 6".to_string(),
            code: "P03-E06".to_string(),
            location_type: LocationType::Rack,
        };
        let existing_n3 = LocationHierarchyNode {
            id: Uuid::now_v7(),
            parent_id: Some(rack_id),
            name: "Nivel 3".to_string(),
            code: "P03-E06-N03".to_string(),
            location_type: LocationType::Level,
        };
        let dup_n3 = suggest_location_code(
            Some(rack_id),
            LocationType::Level,
            "Nivel 3",
            &[wh1.clone(), rack, existing_n3],
        );
        assert_eq!(dup_n3, "P03-E06-N03-02");

        // Sibling fallback when no trailing digits exist.
        assert_eq!(
            suggest_location_code(None, LocationType::Bin, "Cajón", &[]),
            "C01"
        );

        // 64-char truncation occurs before uniqueness check.
        let long_parent_code = "A".repeat(62);
        let long_parent = LocationHierarchyNode {
            id: Uuid::now_v7(),
            parent_id: None,
            name: "Padre largo".to_string(),
            code: long_parent_code.clone(),
            location_type: LocationType::Rack,
        };
        let truncated_base: String = format!("{long_parent_code}-N01").chars().take(64).collect();
        let existing_trunc = LocationHierarchyNode {
            id: Uuid::now_v7(),
            parent_id: Some(long_parent.id),
            name: "Nivel 1".to_string(),
            code: truncated_base.clone(),
            location_type: LocationType::Level,
        };
        let next_trunc = suggest_location_code(
            Some(long_parent.id),
            LocationType::Level,
            "Nivel 1",
            &[long_parent, existing_trunc],
        );
        assert_eq!(next_trunc.chars().count(), 64);
        assert_ne!(next_trunc, truncated_base);
        assert!(next_trunc.ends_with("-02"));

        // Suggested child types follow spatial hierarchy.
        assert_eq!(suggested_child_location_type(None), LocationType::Warehouse);
        assert_eq!(
            suggested_child_location_type(Some(LocationType::Warehouse)),
            LocationType::Aisle
        );
        assert_eq!(
            suggested_child_location_type(Some(LocationType::Zone)),
            LocationType::Aisle
        );
        assert_eq!(
            suggested_child_location_type(Some(LocationType::Aisle)),
            LocationType::Rack
        );
        assert_eq!(
            suggested_child_location_type(Some(LocationType::Rack)),
            LocationType::Level
        );
        assert_eq!(
            suggested_child_location_type(Some(LocationType::Level)),
            LocationType::Position
        );
        assert_eq!(
            suggested_child_location_type(Some(LocationType::Position)),
            LocationType::Bin
        );
    }

    #[test]
    fn format_location_breadcrumb_with_index_is_cycle_and_orphan_safe() {
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        let orphan = Uuid::now_v7();
        let nodes = vec![
            LocationHierarchyNode {
                id: a,
                parent_id: Some(b),
                name: "A".to_string(),
                code: "A".to_string(),
                location_type: LocationType::Zone,
            },
            LocationHierarchyNode {
                id: b,
                parent_id: Some(a),
                name: "B".to_string(),
                code: "B".to_string(),
                location_type: LocationType::Zone,
            },
            LocationHierarchyNode {
                id: orphan,
                parent_id: Some(Uuid::now_v7()),
                name: "Huérfana".to_string(),
                code: "H".to_string(),
                location_type: LocationType::Bin,
            },
        ];
        let idx = build_location_index(&nodes);
        assert_eq!(format_location_breadcrumb_with_index(a, &idx), "B › A");
        assert_eq!(
            format_location_breadcrumb_with_index(orphan, &idx),
            "Huérfana"
        );
        assert_eq!(format_location_breadcrumb_with_index(Uuid::now_v7(), &idx), "");
    }

    #[test]
    fn sort_locations_as_tree_handles_depth_orphans_and_cycles() {
        let wh = Uuid::now_v7();
        let p3 = Uuid::now_v7();
        let e6 = Uuid::now_v7();
        let orphan = Uuid::now_v7();
        let cyc_a = Uuid::now_v7();
        let cyc_b = Uuid::now_v7();

        let nodes = vec![
            LocationHierarchyNode {
                id: e6,
                parent_id: Some(p3),
                name: "Estante 6".to_string(),
                code: "P03-E06".to_string(),
                location_type: LocationType::Rack,
            },
            LocationHierarchyNode {
                id: wh,
                parent_id: None,
                name: "Almacén".to_string(),
                code: "ALM-01".to_string(),
                location_type: LocationType::Warehouse,
            },
            LocationHierarchyNode {
                id: p3,
                parent_id: Some(wh),
                name: "Pasillo 3".to_string(),
                code: "P03".to_string(),
                location_type: LocationType::Aisle,
            },
            LocationHierarchyNode {
                id: orphan,
                parent_id: Some(Uuid::now_v7()),
                name: "Huérfana".to_string(),
                code: "Z01".to_string(),
                location_type: LocationType::Zone,
            },
            LocationHierarchyNode {
                id: cyc_a,
                parent_id: Some(cyc_b),
                name: "Ciclo A".to_string(),
                code: "CYC-A".to_string(),
                location_type: LocationType::Zone,
            },
            LocationHierarchyNode {
                id: cyc_b,
                parent_id: Some(cyc_a),
                name: "Ciclo B".to_string(),
                code: "CYC-B".to_string(),
                location_type: LocationType::Zone,
            },
        ];

        let sorted = sort_locations_as_tree(
            nodes,
            |n| n.id,
            |n| n.parent_id,
            |n| &n.code,
            |n| &n.name,
        );
        assert_eq!(sorted.len(), 6);
        let summary: Vec<(&str, usize)> =
            sorted.iter().map(|(n, d)| (n.code.as_str(), *d)).collect();
        assert_eq!(summary[0], ("ALM-01", 0));
        assert_eq!(summary[1], ("P03", 1));
        assert_eq!(summary[2], ("P03-E06", 2));
        assert_eq!(summary[3], ("Z01", 0));
        assert_eq!(summary[4], ("CYC-A", 0));
        assert_eq!(summary[5], ("CYC-B", 0));
    }
}
