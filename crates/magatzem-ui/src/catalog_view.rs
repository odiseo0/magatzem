use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{
    AssetStatus, CountingUnit, ItemKind, LocationRole, LocationType, UomUsageRole,
    WorkspacePermissions, WorkspaceRole,
};
use uuid::Uuid;

use crate::theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

/// Sub-tabs inside [`CatalogView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatalogTab {
    #[default]
    Items,
    Locations,
    Suppliers,
}

/// Active form field receiving typed characters in [`CatalogView`], preventing HID scanner
/// capture or global search shortcuts from firing while entering text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatalogFocusField {
    #[default]
    None,
    ItemName,
    ItemSku,
    ItemBarcode,
    ItemCategory,
    ItemMinStock,
    ItemParLevel,
    ItemMaintenanceDate,
    ItemMaintenanceNotes,
    UomCode,
    UomLabel,
    UomFactor,
    UomBarcode,
    LocationName,
    LocationCode,
    SupplierName,
    SupplierPhoneCode,
    SupplierPhone,
    SupplierEmail,
    SupplierLeadTime,
}

/// Pure UI view model for a Multi-UOM pack row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItemUomVm {
    pub id: Option<Uuid>,
    pub uom_code: String,
    pub uom_label: String,
    pub factor_to_base: u32,
    pub barcode: Option<String>,
    pub usage_role: UomUsageRole,
}

/// Pure UI view model for a catalog item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogItemVm {
    pub id: Uuid,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub name: String,
    pub photo_media_id: Option<Uuid>,
    pub item_kind: ItemKind,
    pub category: String,
    pub base_unit: CountingUnit,
    pub min_stock: u32,
    pub par_level: u32,
    pub preferred_supplier_id: Option<Uuid>,
    pub default_location_id: Option<Uuid>,
    pub asset_status: Option<AssetStatus>,
    pub maintenance_notes: Option<String>,
    pub next_maintenance_date: Option<String>,
    pub version: i64,
    pub uoms: Vec<CatalogItemUomVm>,
}

/// Pure UI view model for a warehouse location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogLocationVm {
    pub id: Uuid,
    pub name: String,
    pub code: String,
    pub location_type: LocationType,
    pub location_role: LocationRole,
    pub version: i64,
}

/// Pure UI view model for a supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSupplierVm {
    pub id: Uuid,
    pub name: String,
    pub phone_code: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub avg_lead_time_days: Option<i32>,
    pub version: i64,
}

/// Snapshot loaded asynchronously into [`CatalogView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogData {
    pub role: WorkspaceRole,
    pub permissions: WorkspacePermissions,
    pub items: Vec<CatalogItemVm>,
    pub locations: Vec<CatalogLocationVm>,
    pub suppliers: Vec<CatalogSupplierVm>,
}

impl Default for CatalogData {
    fn default() -> Self {
        Self {
            role: WorkspaceRole::Member,
            permissions: WorkspacePermissions::none(),
            items: Vec::new(),
            locations: Vec::new(),
            suppliers: Vec::new(),
        }
    }
}

/// Request emitted when creating or updating a catalog item (with optional Multi-UOMs & photo).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSaveItemRequest {
    pub existing_item_id: Option<Uuid>,
    pub expected_version: Option<i64>,
    pub name: String,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub photo_media_id: Option<Uuid>,
    pub item_kind: ItemKind,
    pub category: String,
    pub base_unit: CountingUnit,
    pub min_stock: u32,
    pub par_level: u32,
    pub preferred_supplier_id: Option<Uuid>,
    pub default_location_id: Option<Uuid>,
    pub asset_status: Option<AssetStatus>,
    pub maintenance_notes: Option<String>,
    pub next_maintenance_date: Option<String>,
    pub uoms: Vec<CatalogItemUomVm>,
}

/// Request emitted when creating or updating a warehouse location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSaveLocationRequest {
    pub existing_location_id: Option<Uuid>,
    pub expected_version: Option<i64>,
    pub name: String,
    pub code: String,
    pub location_type: LocationType,
    pub location_role: LocationRole,
}

/// Request emitted when creating or updating a supplier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogSaveSupplierRequest {
    pub existing_supplier_id: Option<Uuid>,
    pub expected_version: Option<i64>,
    pub name: String,
    pub phone_code: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub avg_lead_time_days: Option<i32>,
}

pub type SaveCatalogItemHandler =
    Arc<dyn Fn(CatalogSaveItemRequest, &mut Window, &mut App) + Send + Sync>;
pub type SaveCatalogLocationHandler =
    Arc<dyn Fn(CatalogSaveLocationRequest, &mut Window, &mut App) + Send + Sync>;
pub type SaveCatalogSupplierHandler =
    Arc<dyn Fn(CatalogSaveSupplierRequest, &mut Window, &mut App) + Send + Sync>;
pub type PickItemPhotoHandler = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;
pub type OpenItemFromCatalogHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;

#[derive(Debug, Clone)]
struct ItemDraft {
    editing_id: Option<Uuid>,
    expected_version: Option<i64>,
    name: String,
    sku: String,
    barcode: String,
    photo_media_id: Option<Uuid>,
    photo_label: Option<String>,
    item_kind: ItemKind,
    category: String,
    base_unit: CountingUnit,
    min_stock: String,
    par_level: String,
    preferred_supplier_id: Option<Uuid>,
    default_location_id: Option<Uuid>,
    asset_status: AssetStatus,
    maintenance_notes: String,
    next_maintenance_date: String,
    uoms: Vec<CatalogItemUomVm>,
    uom_code: String,
    uom_label: String,
    uom_factor: String,
    uom_barcode: String,
    uom_role: UomUsageRole,
}

impl Default for ItemDraft {
    fn default() -> Self {
        Self {
            editing_id: None,
            expected_version: None,
            name: String::new(),
            sku: String::new(),
            barcode: String::new(),
            photo_media_id: None,
            photo_label: None,
            item_kind: ItemKind::Consumable,
            category: "General".to_string(),
            base_unit: CountingUnit::Unit,
            min_stock: "1".to_string(),
            par_level: "5".to_string(),
            preferred_supplier_id: None,
            default_location_id: None,
            asset_status: AssetStatus::Operational,
            maintenance_notes: String::new(),
            next_maintenance_date: String::new(),
            uoms: Vec::new(),
            uom_code: String::new(),
            uom_label: String::new(),
            uom_factor: "10".to_string(),
            uom_barcode: String::new(),
            uom_role: UomUsageRole::Purchase,
        }
    }
}

#[derive(Debug, Clone)]
struct LocationDraft {
    editing_id: Option<Uuid>,
    expected_version: Option<i64>,
    name: String,
    code: String,
    location_type: LocationType,
    location_role: LocationRole,
}

impl Default for LocationDraft {
    fn default() -> Self {
        Self {
            editing_id: None,
            expected_version: None,
            name: String::new(),
            code: String::new(),
            location_type: LocationType::Rack,
            location_role: LocationRole::PickFace,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct SupplierDraft {
    editing_id: Option<Uuid>,
    expected_version: Option<i64>,
    name: String,
    phone_code: String,
    phone: String,
    email: String,
    avg_lead_time_days: String,
}

/// Adaptive Catalog, Locations, Multi-UOM, and Suppliers workspace view built with `laws-of-ux`.
pub struct CatalogView {
    focus_handle: FocusHandle,
    palette: WarehousePalette,
    data: CatalogData,
    active_tab: CatalogTab,
    focus_field: CatalogFocusField,
    item_draft: ItemDraft,
    location_draft: LocationDraft,
    supplier_draft: SupplierDraft,
    feedback: Option<SharedString>,
    on_save_item: Option<SaveCatalogItemHandler>,
    on_save_location: Option<SaveCatalogLocationHandler>,
    on_save_supplier: Option<SaveCatalogSupplierHandler>,
    on_pick_photo: Option<PickItemPhotoHandler>,
    on_open_item: Option<OpenItemFromCatalogHandler>,
}

impl CatalogView {
    #[must_use]
    pub fn new(data: CatalogData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            palette: WarehousePalette::dark(),
            data,
            active_tab: CatalogTab::Items,
            focus_field: CatalogFocusField::None,
            item_draft: ItemDraft::default(),
            location_draft: LocationDraft::default(),
            supplier_draft: SupplierDraft::default(),
            feedback: None,
            on_save_item: None,
            on_save_location: None,
            on_save_supplier: None,
            on_pick_photo: None,
            on_open_item: None,
        }
    }

    #[must_use]
    pub fn with_on_save_item(mut self, handler: SaveCatalogItemHandler) -> Self {
        self.on_save_item = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_save_location(mut self, handler: SaveCatalogLocationHandler) -> Self {
        self.on_save_location = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_save_supplier(mut self, handler: SaveCatalogSupplierHandler) -> Self {
        self.on_save_supplier = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_pick_photo(mut self, handler: PickItemPhotoHandler) -> Self {
        self.on_pick_photo = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_open_item(mut self, handler: OpenItemFromCatalogHandler) -> Self {
        self.on_open_item = Some(handler);
        self
    }

    pub fn replace_data(&mut self, data: CatalogData, cx: &mut Context<Self>) {
        self.data = data;
        cx.notify();
    }

    pub fn set_active_tab(&mut self, tab: CatalogTab, cx: &mut Context<Self>) {
        self.active_tab = tab;
        self.focus_field = CatalogFocusField::None;
        cx.notify();
    }

    pub fn set_focus_field(&mut self, field: CatalogFocusField, cx: &mut Context<Self>) {
        self.focus_field = field;
        cx.notify();
    }

    #[must_use]
    pub const fn focus_field(&self) -> CatalogFocusField {
        self.focus_field
    }

    #[must_use]
    pub const fn is_text_input_focused(&self) -> bool {
        !matches!(self.focus_field, CatalogFocusField::None)
    }

    pub fn set_item_kind(&mut self, kind: ItemKind, cx: &mut Context<Self>) {
        self.item_draft.item_kind = kind;
        if kind != ItemKind::ReusableAsset {
            self.item_draft.maintenance_notes.clear();
            self.item_draft.next_maintenance_date.clear();
        }
        cx.notify();
    }

    pub fn set_item_base_unit(&mut self, unit: CountingUnit, cx: &mut Context<Self>) {
        self.item_draft.base_unit = unit;
        cx.notify();
    }

    pub fn set_asset_status(&mut self, status: AssetStatus, cx: &mut Context<Self>) {
        self.item_draft.asset_status = status;
        cx.notify();
    }

    pub fn set_item_default_location(&mut self, loc_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.item_draft.default_location_id = loc_id;
        cx.notify();
    }

    pub fn set_item_preferred_supplier(&mut self, sup_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.item_draft.preferred_supplier_id = sup_id;
        cx.notify();
    }

    pub fn set_uom_role(&mut self, role: UomUsageRole, cx: &mut Context<Self>) {
        self.item_draft.uom_role = role;
        cx.notify();
    }

    pub fn set_location_type(&mut self, loc_type: LocationType, cx: &mut Context<Self>) {
        self.location_draft.location_type = loc_type;
        cx.notify();
    }

    pub fn set_location_role(&mut self, loc_role: LocationRole, cx: &mut Context<Self>) {
        self.location_draft.location_role = loc_role;
        cx.notify();
    }

    pub fn set_attached_photo(
        &mut self,
        media_id: Uuid,
        label: String,
        cx: &mut Context<Self>,
    ) {
        self.item_draft.photo_media_id = Some(media_id);
        self.item_draft.photo_label = Some(label);
        self.feedback = None;
        cx.notify();
    }

    pub fn trigger_pick_photo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_manage() {
            self.feedback = Some("Sin permiso 'inventory_manage' para adjuntar fotografía.".into());
            cx.notify();
            return false;
        }
        if let Some(handler) = self.on_pick_photo.clone() {
            handler(window, cx);
            return true;
        }
        false
    }

    pub fn set_feedback(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.feedback = message;
        cx.notify();
    }

    #[must_use]
    pub fn feedback(&self) -> Option<&str> {
        self.feedback.as_deref()
    }

    #[must_use]
    pub fn data(&self) -> &CatalogData {
        &self.data
    }

    #[must_use]
    pub const fn draft_item_kind(&self) -> ItemKind {
        self.item_draft.item_kind
    }

    #[must_use]
    pub fn draft_uoms(&self) -> &[CatalogItemUomVm] {
        &self.item_draft.uoms
    }

    /// Loads an existing item into the form for editing.
    pub fn edit_item(&mut self, item_id: Uuid, cx: &mut Context<Self>) {
        if let Some(item) = self.data.items.iter().find(|it| it.id == item_id).cloned() {
            self.active_tab = CatalogTab::Items;
            self.item_draft = ItemDraft {
                editing_id: Some(item.id),
                expected_version: Some(item.version),
                name: item.name,
                sku: item.sku.unwrap_or_default(),
                barcode: item.barcode.unwrap_or_default(),
                photo_media_id: item.photo_media_id,
                photo_label: item.photo_media_id.map(|id| format!("Foto vinculada ({id})")),
                item_kind: item.item_kind,
                category: item.category,
                base_unit: item.base_unit,
                min_stock: item.min_stock.to_string(),
                par_level: item.par_level.to_string(),
                preferred_supplier_id: item.preferred_supplier_id,
                default_location_id: item.default_location_id,
                asset_status: item.asset_status.unwrap_or(AssetStatus::Operational),
                maintenance_notes: item.maintenance_notes.unwrap_or_default(),
                next_maintenance_date: item.next_maintenance_date.unwrap_or_default(),
                uoms: item.uoms,
                ..ItemDraft::default()
            };
            self.feedback = None;
            cx.notify();
        }
    }

    pub fn add_draft_uom(&mut self, cx: &mut Context<Self>) -> bool {
        let code = self.item_draft.uom_code.trim().to_string();
        let label = self.item_draft.uom_label.trim().to_string();
        if code.is_empty() || label.is_empty() {
            self.feedback = Some("Código y etiqueta de presentación UOM son obligatorios.".into());
            cx.notify();
            return false;
        }
        let Ok(factor) = self.item_draft.uom_factor.trim().parse::<u32>() else {
            self.feedback = Some("El factor a unidad base debe ser un entero positivo.".into());
            cx.notify();
            return false;
        };
        if factor == 0 {
            self.feedback = Some("El factor a unidad base debe ser mayor que 0.".into());
            cx.notify();
            return false;
        }
        if self
            .item_draft
            .uoms
            .iter()
            .any(|u| u.uom_code.eq_ignore_ascii_case(&code))
        {
            self.feedback = Some(format!("Ya existe una UOM con código '{code}'.").into());
            cx.notify();
            return false;
        }

        self.item_draft.uoms.push(CatalogItemUomVm {
            id: None,
            uom_code: code,
            uom_label: label,
            factor_to_base: factor,
            barcode: non_empty(&self.item_draft.uom_barcode),
            usage_role: self.item_draft.uom_role,
        });
        self.item_draft.uom_code.clear();
        self.item_draft.uom_label.clear();
        self.item_draft.uom_barcode.clear();
        self.feedback = None;
        cx.notify();
        true
    }

    pub fn submit_item(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_manage() {
            self.feedback =
                Some("Sin permiso 'inventory_manage' para crear o editar artículos.".into());
            cx.notify();
            return false;
        }
        let name = self.item_draft.name.trim().to_string();
        let category = self.item_draft.category.trim().to_string();
        if name.is_empty() || category.is_empty() {
            self.feedback = Some("Nombre y categoría del artículo son obligatorios.".into());
            cx.notify();
            return false;
        }
        let Ok(min_stock) = self.item_draft.min_stock.trim().parse::<u32>() else {
            self.feedback = Some("El stock mínimo debe ser un entero >= 0.".into());
            cx.notify();
            return false;
        };
        let Ok(par_level) = self.item_draft.par_level.trim().parse::<u32>() else {
            self.feedback = Some("El nivel par debe ser un entero >= mínimo.".into());
            cx.notify();
            return false;
        };
        if par_level < min_stock {
            self.feedback = Some("El nivel par debe ser mayor o igual al stock mínimo.".into());
            cx.notify();
            return false;
        }

        let is_asset = self.item_draft.item_kind == ItemKind::ReusableAsset;
        let req = CatalogSaveItemRequest {
            existing_item_id: self.item_draft.editing_id,
            expected_version: self.item_draft.expected_version,
            name,
            sku: non_empty(&self.item_draft.sku),
            barcode: non_empty(&self.item_draft.barcode),
            photo_media_id: self.item_draft.photo_media_id,
            item_kind: self.item_draft.item_kind,
            category,
            base_unit: self.item_draft.base_unit,
            min_stock,
            par_level,
            preferred_supplier_id: self.item_draft.preferred_supplier_id,
            default_location_id: self.item_draft.default_location_id,
            asset_status: is_asset.then_some(self.item_draft.asset_status),
            maintenance_notes: is_asset
                .then(|| non_empty(&self.item_draft.maintenance_notes))
                .flatten(),
            next_maintenance_date: is_asset
                .then(|| non_empty(&self.item_draft.next_maintenance_date))
                .flatten(),
            uoms: self.item_draft.uoms.clone(),
        };
        self.feedback = None;
        self.item_draft = ItemDraft::default();
        cx.notify();

        if let Some(handler) = self.on_save_item.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn submit_location(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_manage() {
            self.feedback = Some("Sin permiso 'inventory_manage' para editar ubicaciones.".into());
            cx.notify();
            return false;
        }
        let name = self.location_draft.name.trim().to_string();
        let code = self.location_draft.code.trim().to_string();
        if name.is_empty() || code.is_empty() {
            self.feedback = Some("Nombre y código de ubicación son obligatorios.".into());
            cx.notify();
            return false;
        }
        let req = CatalogSaveLocationRequest {
            existing_location_id: self.location_draft.editing_id,
            expected_version: self.location_draft.expected_version,
            name,
            code,
            location_type: self.location_draft.location_type,
            location_role: self.location_draft.location_role,
        };
        self.feedback = None;
        self.location_draft = LocationDraft::default();
        cx.notify();

        if let Some(handler) = self.on_save_location.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn submit_supplier(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_manage() {
            self.feedback = Some("Sin permiso 'inventory_manage' para editar proveedores.".into());
            cx.notify();
            return false;
        }
        let name = self.supplier_draft.name.trim().to_string();
        if name.is_empty() {
            self.feedback = Some("El nombre del proveedor es obligatorio.".into());
            cx.notify();
            return false;
        }
        let lead_time = if self.supplier_draft.avg_lead_time_days.trim().is_empty() {
            None
        } else {
            let Ok(days) = self.supplier_draft.avg_lead_time_days.trim().parse::<i32>() else {
                self.feedback = Some("Lead time debe ser un entero >= 0.".into());
                cx.notify();
                return false;
            };
            if days < 0 {
                self.feedback = Some("Lead time debe ser >= 0 días.".into());
                cx.notify();
                return false;
            }
            Some(days)
        };
        let req = CatalogSaveSupplierRequest {
            existing_supplier_id: self.supplier_draft.editing_id,
            expected_version: self.supplier_draft.expected_version,
            name,
            phone_code: non_empty(&self.supplier_draft.phone_code),
            phone: non_empty(&self.supplier_draft.phone),
            email: non_empty(&self.supplier_draft.email),
            avg_lead_time_days: lead_time,
        };
        self.feedback = None;
        self.supplier_draft = SupplierDraft::default();
        cx.notify();

        if let Some(handler) = self.on_save_supplier.clone() {
            handler(req, window, cx);
        }
        true
    }

    fn active_field_mut(&mut self) -> Option<&mut String> {
        match self.focus_field {
            CatalogFocusField::None => None,
            CatalogFocusField::ItemName => Some(&mut self.item_draft.name),
            CatalogFocusField::ItemSku => Some(&mut self.item_draft.sku),
            CatalogFocusField::ItemBarcode => Some(&mut self.item_draft.barcode),
            CatalogFocusField::ItemCategory => Some(&mut self.item_draft.category),
            CatalogFocusField::ItemMinStock => Some(&mut self.item_draft.min_stock),
            CatalogFocusField::ItemParLevel => Some(&mut self.item_draft.par_level),
            CatalogFocusField::ItemMaintenanceDate => {
                Some(&mut self.item_draft.next_maintenance_date)
            }
            CatalogFocusField::ItemMaintenanceNotes => Some(&mut self.item_draft.maintenance_notes),
            CatalogFocusField::UomCode => Some(&mut self.item_draft.uom_code),
            CatalogFocusField::UomLabel => Some(&mut self.item_draft.uom_label),
            CatalogFocusField::UomFactor => Some(&mut self.item_draft.uom_factor),
            CatalogFocusField::UomBarcode => Some(&mut self.item_draft.uom_barcode),
            CatalogFocusField::LocationName => Some(&mut self.location_draft.name),
            CatalogFocusField::LocationCode => Some(&mut self.location_draft.code),
            CatalogFocusField::SupplierName => Some(&mut self.supplier_draft.name),
            CatalogFocusField::SupplierPhoneCode => Some(&mut self.supplier_draft.phone_code),
            CatalogFocusField::SupplierPhone => Some(&mut self.supplier_draft.phone),
            CatalogFocusField::SupplierEmail => Some(&mut self.supplier_draft.email),
            CatalogFocusField::SupplierLeadTime => {
                Some(&mut self.supplier_draft.avg_lead_time_days)
            }
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus_field == CatalogFocusField::None {
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.focus_field = CatalogFocusField::None;
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("backspace") {
            if let Some(buf) = self.active_field_mut()
                && buf.pop().is_some()
            {
                cx.notify();
            }
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("enter") {
            match self.active_tab {
                CatalogTab::Items => {
                    if matches!(
                        self.focus_field,
                        CatalogFocusField::UomCode
                            | CatalogFocusField::UomLabel
                            | CatalogFocusField::UomFactor
                            | CatalogFocusField::UomBarcode
                    ) {
                        self.add_draft_uom(cx);
                    } else {
                        self.submit_item(window, cx);
                    }
                }
                CatalogTab::Locations => {
                    self.submit_location(window, cx);
                }
                CatalogTab::Suppliers => {
                    self.submit_supplier(window, cx);
                }
            }
            return;
        }
        if (event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
            || event.keystroke.modifiers.platform)
            && !event.prefer_character_input
        {
            return;
        }
        if let Some(text) = event.keystroke.key_char.as_deref()
            && !text.is_empty()
            && text.chars().all(|c| !c.is_control())
            && let Some(buf) = self.active_field_mut()
        {
            buf.push_str(text);
            cx.notify();
        }
    }

    fn render_field_box(
        &self,
        id: &'static str,
        label: &'static str,
        value: &str,
        placeholder: &'static str,
        target: CatalogFocusField,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette;
        let active = self.focus_field == target;
        let display = if value.is_empty() { placeholder } else { value };
        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .min_h(px(QUICK_ACTION_MIN_PX))
            .px_2p5()
            .py_1()
            .rounded_sm()
            .border_1()
            .border_color(if active { p.border_active } else { p.border_subtle })
            .bg(p.elevated_bg)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.set_focus_field(target, cx);
                this.focus_handle.focus(window, cx);
            }))
            .flex()
            .flex_col()
            .child(div().text_xs().text_color(p.text_muted).child(label))
            .child(
                div()
                    .text_xs()
                    .font_features(tabular_nums())
                    .text_color(if value.is_empty() {
                        p.text_muted
                    } else {
                        p.text_primary
                    })
                    .child(display.to_string()),
            )
    }

    fn render_items_tab(&self, can_manage: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mut form = div()
            .id("catalog-item-form")
            .debug_selector(|| "catalog-item-form".to_string())
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.surface_bg)
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_primary)
                    .child(if self.item_draft.editing_id.is_some() {
                        "✎ Editar artículo"
                    } else {
                        "+ Nuevo artículo"
                    }),
            );

        if !can_manage {
            form = form.child(
                div()
                    .text_xs()
                    .text_color(p.warning_fg)
                    .child("▲ Modo solo lectura (requiere permiso inventory_manage para modificar catálogo)."),
            );
        } else {
            // Kind selector chips driving progressive disclosure.
            let mut kind_row = div().flex().flex_wrap().items_center().gap_2();
            for (kind, slug, label) in [
                (ItemKind::Consumable, "kind-consumable", "Consumible"),
                (
                    ItemKind::ExpirableConsumable,
                    "kind-expirable",
                    "Caducable (FEFO)",
                ),
                (ItemKind::ReusableAsset, "kind-asset", "Activo reutilizable"),
            ] {
                let active = self.item_draft.item_kind == kind;
                kind_row = kind_row.child(
                    div()
                        .id(slug)
                        .debug_selector(move || slug.to_string())
                        .min_h(px(QUICK_ACTION_MIN_PX))
                        .px_2p5()
                        .rounded_md()
                        .border_1()
                        .border_color(if active { p.border_active } else { p.border_subtle })
                        .bg(if active { p.accent_bg } else { p.elevated_bg })
                        .text_xs()
                        .text_color(if active { p.accent_fg } else { p.text_primary })
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_item_kind(kind, cx);
                        }))
                        .child(label),
                );
            }

            form = form
                .child(kind_row)
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(self.render_field_box(
                            "item-field-name",
                            "Nombre *",
                            &self.item_draft.name,
                            "Ej. Guantes nitrilo",
                            CatalogFocusField::ItemName,
                            cx,
                        ))
                        .child(self.render_field_box(
                            "item-field-sku",
                            "SKU",
                            &self.item_draft.sku,
                            "GUA-01",
                            CatalogFocusField::ItemSku,
                            cx,
                        ))
                        .child(self.render_field_box(
                            "item-field-barcode",
                            "Código barras",
                            &self.item_draft.barcode,
                            "84100000",
                            CatalogFocusField::ItemBarcode,
                            cx,
                        ))
                        .child(self.render_field_box(
                            "item-field-category",
                            "Categoría *",
                            &self.item_draft.category,
                            "General",
                            CatalogFocusField::ItemCategory,
                            cx,
                        ))
                        .child(self.render_field_box(
                            "item-field-min",
                            "Mínimo",
                            &self.item_draft.min_stock,
                            "1",
                            CatalogFocusField::ItemMinStock,
                            cx,
                        ))
                        .child(self.render_field_box(
                            "item-field-par",
                            "Par",
                            &self.item_draft.par_level,
                            "5",
                            CatalogFocusField::ItemParLevel,
                            cx,
                        )),
                )
                .when(
                    self.item_draft.item_kind == ItemKind::ExpirableConsumable,
                    |el| {
                        el.child(
                            div()
                                .id("fefo-expiry-hint")
                                .debug_selector(|| "fefo-expiry-hint".to_string())
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .bg(p.warning_bg)
                                .text_xs()
                                .text_color(p.warning_fg)
                                .child("◷ Regla FEFO activa: todo ingreso positivo exigirá código de lote y fecha de caducidad."),
                        )
                    },
                )
                .when(self.item_draft.item_kind == ItemKind::ReusableAsset, |el| {
                    el.child(
                        div()
                            .id("reusable-asset-fields")
                            .debug_selector(|| "reusable-asset-fields".to_string())
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(self.render_field_box(
                                "item-field-maint-date",
                                "Próx. mantenimiento (YYYY-MM-DD)",
                                &self.item_draft.next_maintenance_date,
                                "2027-06-01",
                                CatalogFocusField::ItemMaintenanceDate,
                                cx,
                            ))
                            .child(self.render_field_box(
                                "item-field-maint-notes",
                                "Notas mantenimiento",
                                &self.item_draft.maintenance_notes,
                                "Calibración anual",
                                CatalogFocusField::ItemMaintenanceNotes,
                                cx,
                            )),
                    )
                })
                // Multi-UOM section + photo picker + submit
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(self.render_field_box(
                            "uom-field-code",
                            "UOM Código",
                            &self.item_draft.uom_code,
                            "CAJA10",
                            CatalogFocusField::UomCode,
                            cx,
                        ))
                        .child(self.render_field_box(
                            "uom-field-label",
                            "Etiqueta UOM",
                            &self.item_draft.uom_label,
                            "Caja x10",
                            CatalogFocusField::UomLabel,
                            cx,
                        ))
                        .child(self.render_field_box(
                            "uom-field-factor",
                            "Factor base",
                            &self.item_draft.uom_factor,
                            "10",
                            CatalogFocusField::UomFactor,
                            cx,
                        ))
                        .child(
                            div()
                                .id("btn-add-uom")
                                .debug_selector(|| "btn-add-uom".to_string())
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .rounded_md()
                                .border_1()
                                .border_color(p.border_subtle)
                                .bg(p.elevated_bg)
                                .text_xs()
                                .text_color(p.text_primary)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.add_draft_uom(cx);
                                }))
                                .child("+ Añadir UOM"),
                        ),
                )
                .when(!self.item_draft.uoms.is_empty(), |el| {
                    let mut uom_list = div().flex().flex_wrap().gap_1p5();
                    for uom in &self.item_draft.uoms {
                        uom_list = uom_list.child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(p.elevated_bg)
                                .font_features(tabular_nums())
                                .text_xs()
                                .text_color(p.text_primary)
                                .child(format!(
                                    "{} · {} (×{})",
                                    uom.uom_code, uom.uom_label, uom.factor_to_base
                                )),
                        );
                    }
                    el.child(uom_list)
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("btn-pick-item-photo")
                                .debug_selector(|| "btn-pick-item-photo".to_string())
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .rounded_md()
                                .border_1()
                                .border_color(p.border_subtle)
                                .bg(p.elevated_bg)
                                .text_xs()
                                .text_color(p.text_primary)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if let Some(handler) = this.on_pick_photo.clone() {
                                        handler(window, cx);
                                    }
                                }))
                                .child(
                                    self.item_draft
                                        .photo_label
                                        .clone()
                                        .unwrap_or_else(|| "📷 Adjuntar foto".to_string()),
                                ),
                        )
                        .child(
                            div()
                                .id("btn-save-item")
                                .debug_selector(|| "btn-save-item".to_string())
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .rounded_md()
                                .border_1()
                                .border_color(p.border_active)
                                .bg(p.accent_bg)
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.accent_fg)
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_item(window, cx);
                                }))
                                .child("✓ Guardar artículo"),
                        ),
                );
        }

        let mut list = div().flex().flex_col().gap_2();
        for item in &self.data.items {
            let item_id = item.id;
            let open_id = format!("catalog-open-item-{item_id}");
            let edit_id = format!("catalog-edit-item-{item_id}");
            let kind_label = match item.item_kind {
                ItemKind::Consumable => "▪ Consumible",
                ItemKind::ExpirableConsumable => "◷ Caducable",
                ItemKind::ReusableAsset => "⚙ Activo",
            };
            list = list.child(
                div()
                    .p_2p5()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(item.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_features(tabular_nums())
                                    .text_color(p.text_muted)
                                    .child(format!(
                                        "{} · {} · {} · UOMs: {}",
                                        item.sku.as_deref().unwrap_or("Sin SKU"),
                                        kind_label,
                                        item.category,
                                        item.uoms.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .when(can_manage, |acts| {
                                acts.child(
                                    div()
                                        .id(ElementId::Name(edit_id.into()))
                                        .min_h(px(QUICK_ACTION_MIN_PX))
                                        .px_2p5()
                                        .rounded_md()
                                        .border_1()
                                        .border_color(p.border_subtle)
                                        .bg(p.elevated_bg)
                                        .text_xs()
                                        .text_color(p.text_primary)
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.edit_item(item_id, cx);
                                        }))
                                        .child("Editar"),
                                )
                            })
                            .child(
                                div()
                                    .id(ElementId::Name(open_id.into()))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_2p5()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .bg(p.elevated_bg)
                                    .text_xs()
                                    .text_color(p.text_primary)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if let Some(handler) = this.on_open_item.clone() {
                                            handler(item_id, window, cx);
                                        }
                                    }))
                                    .child("Ficha →"),
                            ),
                    ),
            );
        }

        div().flex().flex_col().gap_3().child(form).child(list)
    }

    fn render_locations_tab(&self, can_manage: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mut container = div().flex().flex_col().gap_3();
        if can_manage {
            container = container.child(
                div()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.render_field_box(
                        "loc-field-name",
                        "Nombre ubicación *",
                        &self.location_draft.name,
                        "Pasillo C",
                        CatalogFocusField::LocationName,
                        cx,
                    ))
                    .child(self.render_field_box(
                        "loc-field-code",
                        "Código *",
                        &self.location_draft.code,
                        "PAS-C",
                        CatalogFocusField::LocationCode,
                        cx,
                    ))
                    .child(
                        div()
                            .id("btn-save-location")
                            .debug_selector(|| "btn-save-location".to_string())
                            .min_h(px(QUICK_ACTION_MIN_PX))
                            .px_3()
                            .rounded_md()
                            .border_1()
                            .border_color(p.border_active)
                            .bg(p.accent_bg)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.accent_fg)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_location(window, cx);
                            }))
                            .child("✓ Guardar ubicación"),
                    ),
            );
        }
        for loc in &self.data.locations {
            container = container.child(
                div()
                    .p_2p5()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text_primary)
                            .child(format!("{} ({})", loc.name, loc.code)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_features(tabular_nums())
                            .text_color(p.text_muted)
                            .child(format!(
                                "{} · v{}",
                                location_role_label(loc.location_role),
                                loc.version
                            )),
                    ),
            );
        }
        container
    }

    fn render_suppliers_tab(&self, can_manage: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let mut container = div().flex().flex_col().gap_3();
        if can_manage {
            container = container.child(
                div()
                    .p_3()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(self.render_field_box(
                        "sup-field-name",
                        "Proveedor *",
                        &self.supplier_draft.name,
                        "Distribuidora Central",
                        CatalogFocusField::SupplierName,
                        cx,
                    ))
                    .child(self.render_field_box(
                        "sup-field-phone",
                        "Teléfono WhatsApp",
                        &self.supplier_draft.phone,
                        "600112233",
                        CatalogFocusField::SupplierPhone,
                        cx,
                    ))
                    .child(self.render_field_box(
                        "sup-field-lead",
                        "Lead time (días)",
                        &self.supplier_draft.avg_lead_time_days,
                        "3",
                        CatalogFocusField::SupplierLeadTime,
                        cx,
                    ))
                    .child(
                        div()
                            .id("btn-save-supplier")
                            .debug_selector(|| "btn-save-supplier".to_string())
                            .min_h(px(QUICK_ACTION_MIN_PX))
                            .px_3()
                            .rounded_md()
                            .border_1()
                            .border_color(p.border_active)
                            .bg(p.accent_bg)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.accent_fg)
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_supplier(window, cx);
                            }))
                            .child("✓ Guardar proveedor"),
                    ),
            );
        }
        for sup in &self.data.suppliers {
            container = container.child(
                div()
                    .p_2p5()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .flex()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .text_color(p.text_primary)
                            .child(sup.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_features(tabular_nums())
                            .text_color(p.text_muted)
                            .child(format!(
                                "{} {} · Lead: {}",
                                sup.phone_code.as_deref().unwrap_or(""),
                                sup.phone.as_deref().unwrap_or("Sin teléfono"),
                                sup.avg_lead_time_days
                                    .map_or_else(|| "—".to_string(), |d| format!("{d} d"))
                            )),
                    ),
            );
        }
        container
    }
}

impl Focusable for CatalogView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CatalogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let can_manage = self.data.permissions.can_manage();

        let mut tabs_row = div().flex().items_center().gap_2();
        for (tab, slug, label) in [
            (CatalogTab::Items, "cat-tab-items", "▤ Artículos"),
            (CatalogTab::Locations, "cat-tab-locations", "⌖ Ubicaciones"),
            (CatalogTab::Suppliers, "cat-tab-suppliers", "☎ Proveedores"),
        ] {
            let active = self.active_tab == tab;
            tabs_row = tabs_row.child(
                div()
                    .id(slug)
                    .debug_selector(move || slug.to_string())
                    .min_h(px(QUICK_ACTION_MIN_PX))
                    .px_3()
                    .rounded_md()
                    .border_1()
                    .border_color(if active { p.border_active } else { p.border_subtle })
                    .bg(if active { p.accent_bg } else { p.elevated_bg })
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(if active { p.accent_fg } else { p.text_primary })
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_active_tab(tab, cx);
                    }))
                    .child(label),
            );
        }

        let body = match self.active_tab {
            CatalogTab::Items => self.render_items_tab(can_manage, cx).into_any_element(),
            CatalogTab::Locations => self.render_locations_tab(can_manage, cx).into_any_element(),
            CatalogTab::Suppliers => self.render_suppliers_tab(can_manage, cx).into_any_element(),
        };

        div()
            .id("catalog-view-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(p.app_bg)
            .text_color(p.text_primary)
            .child(tabs_row)
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.banner_border)
                        .bg(p.banner_bg)
                        .text_xs()
                        .text_color(p.critical_fg)
                        .child(format!("✕ {msg}")),
                )
            })
            .child(body)
    }
}

fn location_role_label(role: LocationRole) -> &'static str {
    match role {
        LocationRole::PickFace => "Picking",
        LocationRole::Reserve => "Reserva",
        LocationRole::Dock => "Muelle",
        LocationRole::Quarantine => "Cuarentena",
        LocationRole::Transit => "Tránsito",
    }
}

fn non_empty(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}
