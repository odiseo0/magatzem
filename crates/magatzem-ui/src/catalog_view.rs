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

use crate::components::{
    BannerTone, ButtonSize, ButtonVariant, StatusTone, TableAlign, TableColumn,
    is_paste_shortcut, read_clipboard_sanitized, render_banner, render_button, render_empty_state,
    render_empty_state_with_action, render_feedback_banner, render_filter_chip, render_kpi_tile,
    render_modal, render_page_header, render_search_bar_plain, render_segmented_tab,
    render_status_badge, render_table_columns_header, render_table_scroll_wrap, render_table_shell,
    render_tech_tag, render_text_field, table_min_width_px,
};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, WarehousePalette, active_palette, tabular_nums};

/// Sub-tabs inside [`CatalogView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatalogTab {
    #[default]
    Items,
    Locations,
    Suppliers,
}

/// Active create/edit modal dialog inside [`CatalogView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogModal {
    Item,
    Location,
    Supplier,
}

/// Active form field receiving typed characters in [`CatalogView`], preventing HID scanner
/// capture or global search shortcuts from firing while entering text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CatalogFocusField {
    #[default]
    None,
    Search,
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
    LocationName,
    LocationCode,
    SupplierName,
    SupplierPhoneCode,
    SupplierPhone,
    SupplierEmail,
    SupplierLeadTime,
    SupplierNotes,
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
    pub notes: Option<String>,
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
    pub notes: Option<String>,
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
    notes: String,
}

#[derive(Debug, Clone)]
enum PendingCatalogSubmit {
    Item(Box<ItemDraft>),
    Location(LocationDraft),
    Supplier(SupplierDraft),
}

/// Adaptive Catalog, Locations, Multi-UOM, and Suppliers workspace view with modal forms and multi-column tables.
pub struct CatalogView {
    focus_handle: FocusHandle,
    data: CatalogData,
    active_tab: CatalogTab,
    active_modal: Option<CatalogModal>,
    search_query: String,
    focus_field: CatalogFocusField,
    item_draft: ItemDraft,
    location_draft: LocationDraft,
    supplier_draft: SupplierDraft,
    pending_submit: Option<PendingCatalogSubmit>,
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
            data,
            active_tab: CatalogTab::Items,
            active_modal: None,
            search_query: String::new(),
            focus_field: CatalogFocusField::None,
            item_draft: ItemDraft::default(),
            location_draft: LocationDraft::default(),
            supplier_draft: SupplierDraft::default(),
            pending_submit: None,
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
        if self.active_tab != tab {
            self.search_query.clear();
        }
        self.active_tab = tab;
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
        self.feedback = None;
        cx.notify();
    }

    pub fn set_search_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.search_query = query.into();
        cx.notify();
    }

    #[must_use]
    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    #[must_use]
    pub const fn active_modal(&self) -> Option<CatalogModal> {
        self.active_modal
    }

    pub fn open_new_item_modal(&mut self, cx: &mut Context<Self>) {
        self.active_tab = CatalogTab::Items;
        self.item_draft = ItemDraft::default();
        self.active_modal = Some(CatalogModal::Item);
        self.focus_field = CatalogFocusField::ItemName;
        self.feedback = None;
        cx.notify();
    }

    pub fn open_new_location_modal(&mut self, cx: &mut Context<Self>) {
        self.active_tab = CatalogTab::Locations;
        self.location_draft = LocationDraft::default();
        self.active_modal = Some(CatalogModal::Location);
        self.focus_field = CatalogFocusField::LocationName;
        self.feedback = None;
        cx.notify();
    }

    pub fn open_new_supplier_modal(&mut self, cx: &mut Context<Self>) {
        self.active_tab = CatalogTab::Suppliers;
        self.supplier_draft = SupplierDraft::default();
        self.active_modal = Some(CatalogModal::Supplier);
        self.focus_field = CatalogFocusField::SupplierName;
        self.feedback = None;
        cx.notify();
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        match self.active_modal {
            Some(CatalogModal::Item) => self.item_draft = ItemDraft::default(),
            Some(CatalogModal::Location) => self.location_draft = LocationDraft::default(),
            Some(CatalogModal::Supplier) => self.supplier_draft = SupplierDraft::default(),
            None => {}
        }
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
        self.feedback = None;
        cx.notify();
    }

    /// Clears the pending submit snapshot after background SQLite persistence succeeds.
    pub fn confirm_submission(&mut self) {
        self.pending_submit = None;
    }

    /// Reopens the corresponding modal with typed draft intact when async persistence fails.
    pub fn restore_failed_submission(&mut self, error: SharedString, cx: &mut Context<Self>) {
        if let Some(snap) = self.pending_submit.take() {
            match snap {
                PendingCatalogSubmit::Item(draft) => {
                    self.active_tab = CatalogTab::Items;
                    self.item_draft = *draft;
                    self.active_modal = Some(CatalogModal::Item);
                    self.focus_field = CatalogFocusField::ItemName;
                }
                PendingCatalogSubmit::Location(draft) => {
                    self.active_tab = CatalogTab::Locations;
                    self.location_draft = draft;
                    self.active_modal = Some(CatalogModal::Location);
                    self.focus_field = CatalogFocusField::LocationName;
                }
                PendingCatalogSubmit::Supplier(draft) => {
                    self.active_tab = CatalogTab::Suppliers;
                    self.supplier_draft = draft;
                    self.active_modal = Some(CatalogModal::Supplier);
                    self.focus_field = CatalogFocusField::SupplierName;
                }
            }
        }
        self.feedback = Some(error);
        cx.notify();
    }

    #[must_use]
    pub fn draft_item_name(&self) -> &str {
        &self.item_draft.name
    }

    #[must_use]
    pub fn draft_item_min_stock(&self) -> &str {
        &self.item_draft.min_stock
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

    /// Loads an existing item into the modal form for editing.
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
            self.active_modal = Some(CatalogModal::Item);
            self.focus_field = CatalogFocusField::ItemName;
            self.feedback = None;
            cx.notify();
        }
    }

    /// Loads an existing location into the modal form for editing.
    pub fn edit_location(&mut self, location_id: Uuid, cx: &mut Context<Self>) {
        if let Some(loc) = self.data.locations.iter().find(|l| l.id == location_id).cloned() {
            self.active_tab = CatalogTab::Locations;
            self.location_draft = LocationDraft {
                editing_id: Some(loc.id),
                expected_version: Some(loc.version),
                name: loc.name,
                code: loc.code,
                location_type: loc.location_type,
                location_role: loc.location_role,
            };
            self.active_modal = Some(CatalogModal::Location);
            self.focus_field = CatalogFocusField::LocationName;
            self.feedback = None;
            cx.notify();
        }
    }

    /// Loads an existing supplier into the modal form for editing.
    pub fn edit_supplier(&mut self, supplier_id: Uuid, cx: &mut Context<Self>) {
        if let Some(sup) = self.data.suppliers.iter().find(|s| s.id == supplier_id).cloned() {
            self.active_tab = CatalogTab::Suppliers;
            self.supplier_draft = SupplierDraft {
                editing_id: Some(sup.id),
                expected_version: Some(sup.version),
                name: sup.name,
                phone_code: sup.phone_code.unwrap_or_default(),
                phone: sup.phone.unwrap_or_default(),
                email: sup.email.unwrap_or_default(),
                avg_lead_time_days: sup
                    .avg_lead_time_days
                    .map_or_else(String::new, |d| d.to_string()),
                notes: sup.notes.unwrap_or_default(),
            };
            self.active_modal = Some(CatalogModal::Supplier);
            self.focus_field = CatalogFocusField::SupplierName;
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
            barcode: None,
            usage_role: self.item_draft.uom_role,
        });
        self.item_draft.uom_code.clear();
        self.item_draft.uom_label.clear();
        self.feedback = None;
        cx.notify();
        true
    }

    pub fn remove_draft_uom(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.item_draft.uoms.len() {
            self.item_draft.uoms.remove(index);
            cx.notify();
        }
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
        self.pending_submit = Some(PendingCatalogSubmit::Item(Box::new(self.item_draft.clone())));
        self.feedback = None;
        self.item_draft = ItemDraft::default();
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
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
        self.pending_submit = Some(PendingCatalogSubmit::Location(self.location_draft.clone()));
        self.feedback = None;
        self.location_draft = LocationDraft::default();
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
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
                self.feedback = Some("El plazo de entrega debe ser un entero >= 0.".into());
                cx.notify();
                return false;
            };
            if days < 0 {
                self.feedback = Some("El plazo de entrega debe ser >= 0 días.".into());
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
            notes: non_empty(&self.supplier_draft.notes),
        };
        self.pending_submit = Some(PendingCatalogSubmit::Supplier(self.supplier_draft.clone()));
        self.feedback = None;
        self.supplier_draft = SupplierDraft::default();
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
        cx.notify();

        if let Some(handler) = self.on_save_supplier.clone() {
            handler(req, window, cx);
        }
        true
    }

    fn active_field_mut(&mut self) -> Option<&mut String> {
        match self.focus_field {
            CatalogFocusField::None => None,
            CatalogFocusField::Search => Some(&mut self.search_query),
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
            CatalogFocusField::LocationName => Some(&mut self.location_draft.name),
            CatalogFocusField::LocationCode => Some(&mut self.location_draft.code),
            CatalogFocusField::SupplierName => Some(&mut self.supplier_draft.name),
            CatalogFocusField::SupplierPhoneCode => Some(&mut self.supplier_draft.phone_code),
            CatalogFocusField::SupplierPhone => Some(&mut self.supplier_draft.phone),
            CatalogFocusField::SupplierEmail => Some(&mut self.supplier_draft.email),
            CatalogFocusField::SupplierLeadTime => {
                Some(&mut self.supplier_draft.avg_lead_time_days)
            }
            CatalogFocusField::SupplierNotes => Some(&mut self.supplier_draft.notes),
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            if self.active_modal.is_some() {
                self.close_modal(cx);
                return;
            }
            if self.focus_field == CatalogFocusField::Search {
                self.search_query.clear();
                self.focus_field = CatalogFocusField::None;
                cx.notify();
                return;
            }
            self.focus_field = CatalogFocusField::None;
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("tab")
            && let Some(modal) = self.active_modal
        {
            let rev = event.keystroke.modifiers.shift;
            let fields: Vec<CatalogFocusField> = match modal {
                CatalogModal::Item => {
                    let mut v = vec![
                        CatalogFocusField::ItemName,
                        CatalogFocusField::ItemSku,
                        CatalogFocusField::ItemBarcode,
                        CatalogFocusField::ItemCategory,
                        CatalogFocusField::ItemMinStock,
                        CatalogFocusField::ItemParLevel,
                    ];
                    if self.item_draft.item_kind == ItemKind::ReusableAsset {
                        v.push(CatalogFocusField::ItemMaintenanceDate);
                        v.push(CatalogFocusField::ItemMaintenanceNotes);
                    }
                    v.extend([
                        CatalogFocusField::UomCode,
                        CatalogFocusField::UomLabel,
                        CatalogFocusField::UomFactor,
                    ]);
                    v
                }
                CatalogModal::Location => vec![
                    CatalogFocusField::LocationName,
                    CatalogFocusField::LocationCode,
                ],
                CatalogModal::Supplier => vec![
                    CatalogFocusField::SupplierName,
                    CatalogFocusField::SupplierPhoneCode,
                    CatalogFocusField::SupplierPhone,
                    CatalogFocusField::SupplierEmail,
                    CatalogFocusField::SupplierLeadTime,
                    CatalogFocusField::SupplierNotes,
                ],
            };
            let pos = fields.iter().position(|f| *f == self.focus_field);
            self.focus_field = match pos {
                Some(i) => {
                    let next = if rev {
                        (i + fields.len() - 1) % fields.len()
                    } else {
                        (i + 1) % fields.len()
                    };
                    fields[next]
                }
                None => fields[0],
            };
            cx.notify();
            return;
        }
        if self.focus_field == CatalogFocusField::None {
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
            if self.focus_field == CatalogFocusField::Search {
                return;
            }
            match self.active_tab {
                CatalogTab::Items => {
                    if matches!(
                        self.focus_field,
                        CatalogFocusField::UomCode
                            | CatalogFocusField::UomLabel
                            | CatalogFocusField::UomFactor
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
        let field = self.focus_field;
        let char_allowed = |c: char| -> bool {
            match field {
                CatalogFocusField::ItemMinStock
                | CatalogFocusField::ItemParLevel
                | CatalogFocusField::UomFactor
                | CatalogFocusField::SupplierLeadTime => c.is_ascii_digit(),
                CatalogFocusField::SupplierPhoneCode => c.is_ascii_digit() || c == '+',
                CatalogFocusField::ItemMaintenanceDate => c.is_ascii_digit() || c == '-',
                _ => true,
            }
        };
        if is_paste_shortcut(event) {
            if let Some(pasted) = read_clipboard_sanitized(cx, char_allowed)
                && let Some(buf) = self.active_field_mut()
            {
                buf.push_str(&pasted);
                cx.notify();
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
            && text.chars().all(|c| !c.is_control() && char_allowed(c))
            && let Some(buf) = self.active_field_mut()
        {
            buf.push_str(text);
            cx.notify();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_field_box(
        &self,
        p: WarehousePalette,
        id: &'static str,
        label: &'static str,
        value: &str,
        placeholder: &'static str,
        target: CatalogFocusField,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.focus_field == target;
        render_text_field(
            p,
            id,
            Some(id.to_string()),
            label,
            value,
            placeholder,
            active,
            None,
            cx.listener(move |this, _, window, cx| {
                this.set_focus_field(target, cx);
                this.focus_handle.focus(window, cx);
            }),
        )
    }

    fn render_summary_kpis(&self, p: WarehousePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let expirable_count = self
            .data
            .items
            .iter()
            .filter(|i| i.item_kind == ItemKind::ExpirableConsumable)
            .count();
        let asset_count = self
            .data
            .items
            .iter()
            .filter(|i| i.item_kind == ItemKind::ReusableAsset)
            .count();

        div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(render_kpi_tile(
                p,
                "cat-kpi-items",
                None,
                "ARTÍCULOS",
                self.data.items.len().to_string(),
                Some(format!("{expirable_count} caducables · {asset_count} activos").into()),
                IconName::Package,
                StatusTone::Neutral,
                self.active_tab == CatalogTab::Items,
                Some(Box::new(cx.listener(|this, _, _, cx| {
                    this.set_active_tab(CatalogTab::Items, cx);
                }))),
            ))
            .child(render_kpi_tile(
                p,
                "cat-kpi-locations",
                None,
                "UBICACIONES",
                self.data.locations.len().to_string(),
                Some("Zonas, pasillos y estanterías".into()),
                IconName::MapPin,
                StatusTone::Neutral,
                self.active_tab == CatalogTab::Locations,
                Some(Box::new(cx.listener(|this, _, _, cx| {
                    this.set_active_tab(CatalogTab::Locations, cx);
                }))),
            ))
            .child(render_kpi_tile(
                p,
                "cat-kpi-suppliers",
                None,
                "PROVEEDORES",
                self.data.suppliers.len().to_string(),
                Some("Contacto WhatsApp y plazos".into()),
                IconName::Buildings,
                StatusTone::Neutral,
                self.active_tab == CatalogTab::Suppliers,
                Some(Box::new(cx.listener(|this, _, _, cx| {
                    this.set_active_tab(CatalogTab::Suppliers, cx);
                }))),
            ))
    }

    fn render_toolbar(
        &self,
        p: WarehousePalette,
        can_manage: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (placeholder, cta_id, cta_label) = match self.active_tab {
            CatalogTab::Items => (
                "Buscar artículo por nombre, SKU, código o categoría...",
                "btn-new-item",
                "Nuevo artículo",
            ),
            CatalogTab::Locations => (
                "Buscar ubicación por nombre o código...",
                "btn-new-location",
                "Nueva ubicación",
            ),
            CatalogTab::Suppliers => (
                "Buscar proveedor por nombre, teléfono, correo o notas...",
                "btn-new-supplier",
                "Nuevo proveedor",
            ),
        };

        div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(div().flex_1().min_w(px(260.0)).child(render_search_bar_plain(
                p,
                "catalog-search-input",
                &self.search_query,
                placeholder,
                self.focus_field == CatalogFocusField::Search,
                cx.listener(|this, _, window, cx| {
                    this.set_focus_field(CatalogFocusField::Search, cx);
                    this.focus_handle.focus(window, cx);
                }),
                cx.listener(|this, _, _, cx| {
                    this.set_search_query("", cx);
                }),
            )))
            .when(can_manage, |row| {
                row.child(render_button(
                    p,
                    cta_id,
                    Some(cta_id.to_string()),
                    cta_label,
                    Some(IconName::Plus),
                    ButtonVariant::Primary,
                    ButtonSize::Md,
                    false,
                    cx.listener(|this, _, window, cx| {
                        match this.active_tab {
                            CatalogTab::Items => this.open_new_item_modal(cx),
                            CatalogTab::Locations => this.open_new_location_modal(cx),
                            CatalogTab::Suppliers => this.open_new_supplier_modal(cx),
                        }
                        this.focus_handle.focus(window, cx);
                    }),
                ))
            })
    }

    fn render_items_tab(
        &self,
        p: WarehousePalette,
        can_manage: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let needle = self.search_query.trim().to_lowercase();
        let filtered: Vec<&CatalogItemVm> = self
            .data
            .items
            .iter()
            .filter(|item| {
                if needle.is_empty() {
                    return true;
                }
                item.name.to_lowercase().contains(&needle)
                    || item.category.to_lowercase().contains(&needle)
                    || item
                        .sku
                        .as_deref()
                        .is_some_and(|s| s.to_lowercase().contains(&needle))
                    || item
                        .barcode
                        .as_deref()
                        .is_some_and(|b| b.to_lowercase().contains(&needle))
            })
            .collect();

        let item_cols = [
            TableColumn::flex("ARTÍCULO", 180.0, TableAlign::Left),
            TableColumn::fixed("SKU", 116.0, TableAlign::Left),
            TableColumn::fixed("CATEGORÍA", 116.0, TableAlign::Left),
            TableColumn::fixed("TIPO", 124.0, TableAlign::Left),
            TableColumn::fixed("MÍN / PAR", 88.0, TableAlign::Right),
            TableColumn::fixed("ACCIONES", 156.0, TableAlign::Right),
        ];
        let mut rows_wrap = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &item_cols));

        if filtered.is_empty() {
            if self.data.items.is_empty() {
                rows_wrap = rows_wrap.child(render_empty_state(
                    p,
                    IconName::Package,
                    "Sin artículos en el catálogo",
                    Some("Pulsa «Nuevo artículo» arriba para registrar tu primer SKU.".into()),
                ));
            } else {
                rows_wrap = rows_wrap.child(render_empty_state_with_action(
                    p,
                    IconName::Package,
                    "Sin artículos que coincidan con la búsqueda",
                    Some("Prueba otro nombre, SKU o limpia el buscador.".into()),
                    Some(
                        render_button(
                            p,
                            "cat-items-clear-search",
                            None,
                            "Limpiar búsqueda",
                            Some(IconName::X),
                            ButtonVariant::Secondary,
                            ButtonSize::Sm,
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.set_search_query("", cx);
                            }),
                        )
                        .into_any_element(),
                    ),
                ));
            }
        } else {
            let total = filtered.len();
            for (idx, item) in filtered.into_iter().enumerate() {
                let item_id = item.id;
                let open_id = format!("catalog-open-item-{item_id}");
                let edit_id = format!("catalog-edit-item-{item_id}");
                let (kind_tone, kind_icon, kind_label) = match item.item_kind {
                    ItemKind::Consumable => (StatusTone::Neutral, IconName::Cube, "Consumible"),
                    ItemKind::ExpirableConsumable => {
                        (StatusTone::Warning, IconName::Clock, "Caducable")
                    }
                    ItemKind::ReusableAsset => (StatusTone::Accent, IconName::Wrench, "Activo"),
                };
                rows_wrap = rows_wrap.child(
                    div()
                        .id(ElementId::Name(format!("cat-item-{item_id}").into()))
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .flex()
                        .items_center()
                        .gap_3()
                        // Col 1: ARTÍCULO
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(180.0))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_BODY))
                                        .line_height(px(24.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(item.name.clone()),
                                )
                                .when(!item.uoms.is_empty(), |col| {
                                    col.child(
                                        div()
                                            .font_family(FONT_UI)
                                            .font_features(tabular_nums())
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(16.0))
                                            .text_color(p.text_muted)
                                            .child(format!("{} presentaciones UOM", item.uoms.len())),
                                    )
                                }),
                        )
                        // Col 2: SKU
                        .child(
                            div()
                                .w(px(116.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(match item.sku.as_deref() {
                                    Some(sku) => render_tech_tag(p, sku.to_string()).into_any_element(),
                                    None => div()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_muted)
                                        .child("Sin SKU")
                                        .into_any_element(),
                                }),
                        )
                        // Col 3: CATEGORÍA
                        .child(
                            div()
                                .w(px(116.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(item.category.clone()),
                        )
                        // Col 4: TIPO
                        .child(
                            div()
                                .w(px(124.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .child(render_status_badge(p, kind_tone, kind_icon, kind_label)),
                        )
                        // Col 5: MÍN / PAR
                        .child(
                            div()
                                .w(px(88.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .text_right()
                                .child(format!("{} / {}", item.min_stock, item.par_level)),
                        )
                        // Col 6: ACCIONES
                        .child(
                            div()
                                .w(px(156.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap_2()
                                .when(can_manage, |acts| {
                                    acts.child(render_button(
                                        p,
                                        ElementId::Name(edit_id.into()),
                                        None,
                                        "Editar",
                                        None,
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.edit_item(item_id, cx);
                                            this.focus_handle.focus(window, cx);
                                        }),
                                    ))
                                })
                                .child(render_button(
                                    p,
                                    ElementId::Name(open_id.into()),
                                    None,
                                    "Ficha",
                                    Some(IconName::ArrowRight),
                                    ButtonVariant::Ghost,
                                    ButtonSize::Sm,
                                    false,
                                    cx.listener(move |this, _, window, cx| {
                                        if let Some(handler) = this.on_open_item.clone() {
                                            handler(item_id, window, cx);
                                        }
                                    }),
                                )),
                        ),
                );
            }
        }

        render_table_shell(p, "catalog-items-table").child(render_table_scroll_wrap(
            "catalog-items-scroll",
            table_min_width_px(&item_cols, 0.0),
            rows_wrap.into_any_element(),
        ))
    }

    fn render_locations_tab(
        &self,
        p: WarehousePalette,
        can_manage: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let needle = self.search_query.trim().to_lowercase();
        let filtered: Vec<&CatalogLocationVm> = self
            .data
            .locations
            .iter()
            .filter(|loc| {
                if needle.is_empty() {
                    return true;
                }
                loc.name.to_lowercase().contains(&needle)
                    || loc.code.to_lowercase().contains(&needle)
            })
            .collect();

        let loc_cols = [
            TableColumn::flex("UBICACIÓN", 200.0, TableAlign::Left),
            TableColumn::fixed("CÓDIGO", 116.0, TableAlign::Left),
            TableColumn::fixed("TIPO", 116.0, TableAlign::Left),
            TableColumn::fixed("ROL", 116.0, TableAlign::Left),
            TableColumn::fixed("VERSIÓN", 76.0, TableAlign::Right),
            TableColumn::fixed("ACCIONES", 96.0, TableAlign::Right),
        ];
        let mut rows_wrap = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &loc_cols));

        if filtered.is_empty() {
            if self.data.locations.is_empty() {
                rows_wrap = rows_wrap.child(render_empty_state(
                    p,
                    IconName::MapPin,
                    "Sin ubicaciones registradas",
                    Some("Pulsa «Nueva ubicación» para definir zonas, pasillos o estanterías.".into()),
                ));
            } else {
                rows_wrap = rows_wrap.child(render_empty_state_with_action(
                    p,
                    IconName::MapPin,
                    "Sin ubicaciones que coincidan con la búsqueda",
                    Some("Prueba otro nombre, código o limpia el buscador.".into()),
                    Some(
                        render_button(
                            p,
                            "cat-locs-clear-search",
                            None,
                            "Limpiar búsqueda",
                            Some(IconName::X),
                            ButtonVariant::Secondary,
                            ButtonSize::Sm,
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.set_search_query("", cx);
                            }),
                        )
                        .into_any_element(),
                    ),
                ));
            }
        } else {
            let total = filtered.len();
            for (idx, loc) in filtered.into_iter().enumerate() {
                let loc_id = loc.id;
                rows_wrap = rows_wrap.child(
                    div()
                        .id(ElementId::Name(format!("cat-loc-{loc_id}").into()))
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.0))
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_BODY))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(loc.name.clone()),
                        )
                        .child(
                            div()
                                .w(px(116.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .child(render_tech_tag(p, loc.code.clone())),
                        )
                        .child(
                            div()
                                .w(px(116.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(location_type_label(loc.location_type)),
                        )
                        .child(
                            div()
                                .w(px(116.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(location_role_label(loc.location_role)),
                        )
                        .child(
                            div()
                                .w(px(76.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_muted)
                                .text_right()
                                .child(format!("v{}", loc.version)),
                        )
                        .child(
                            div()
                                .w(px(96.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .when(can_manage, |acts| {
                                    acts.child(render_button(
                                        p,
                                        ElementId::Name(format!("cat-edit-loc-{loc_id}").into()),
                                        None,
                                        "Editar",
                                        None,
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.edit_location(loc_id, cx);
                                            this.focus_handle.focus(window, cx);
                                        }),
                                    ))
                                }),
                        ),
                );
            }
        }
        render_table_shell(p, "catalog-locations-table").child(render_table_scroll_wrap(
            "catalog-locations-scroll",
            table_min_width_px(&loc_cols, 0.0),
            rows_wrap.into_any_element(),
        ))
    }

    fn render_suppliers_tab(
        &self,
        p: WarehousePalette,
        can_manage: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let needle = self.search_query.trim().to_lowercase();
        let filtered: Vec<&CatalogSupplierVm> = self
            .data
            .suppliers
            .iter()
            .filter(|sup| {
                if needle.is_empty() {
                    return true;
                }
                sup.name.to_lowercase().contains(&needle)
                    || sup
                        .phone
                        .as_deref()
                        .is_some_and(|ph| ph.to_lowercase().contains(&needle))
                    || sup
                        .email
                        .as_deref()
                        .is_some_and(|em| em.to_lowercase().contains(&needle))
                    || sup
                        .notes
                        .as_deref()
                        .is_some_and(|nt| nt.to_lowercase().contains(&needle))
            })
            .collect();

        let sup_cols = [
            TableColumn::flex("PROVEEDOR", 200.0, TableAlign::Left),
            TableColumn::fixed("WHATSAPP", 160.0, TableAlign::Left),
            TableColumn::fixed("CORREO", 196.0, TableAlign::Left),
            TableColumn::fixed("PLAZO", 104.0, TableAlign::Right),
            TableColumn::fixed("ACCIONES", 96.0, TableAlign::Right),
        ];
        let mut rows_wrap = div()
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &sup_cols));

        if filtered.is_empty() {
            if self.data.suppliers.is_empty() {
                rows_wrap = rows_wrap.child(render_empty_state(
                    p,
                    IconName::Buildings,
                    "Sin proveedores registrados",
                    Some(
                        "Pulsa «Nuevo proveedor» para añadir contacto de WhatsApp, correo, plazo y notas."
                            .into(),
                    ),
                ));
            } else {
                rows_wrap = rows_wrap.child(render_empty_state_with_action(
                    p,
                    IconName::Buildings,
                    "Sin proveedores que coincidan con la búsqueda",
                    Some("Prueba otro nombre, contacto o limpia el buscador.".into()),
                    Some(
                        render_button(
                            p,
                            "cat-sups-clear-search",
                            None,
                            "Limpiar búsqueda",
                            Some(IconName::X),
                            ButtonVariant::Secondary,
                            ButtonSize::Sm,
                            false,
                            cx.listener(|this, _, _, cx| {
                                this.set_search_query("", cx);
                            }),
                        )
                        .into_any_element(),
                    ),
                ));
            }
        } else {
            let total = filtered.len();
            for (idx, sup) in filtered.into_iter().enumerate() {
                let sup_id = sup.id;
                let whatsapp = match (sup.phone_code.as_deref(), sup.phone.as_deref()) {
                    (Some(code), Some(phone)) => format!("{code} {phone}"),
                    (None, Some(phone)) => phone.to_string(),
                    _ => "Sin teléfono".to_string(),
                };
                let email = sup.email.as_deref().unwrap_or("—");
                let lead = sup
                    .avg_lead_time_days
                    .map_or_else(|| "—".to_string(), |d| format!("{d} días"));

                rows_wrap = rows_wrap.child(
                    div()
                        .id(ElementId::Name(format!("cat-sup-{sup_id}").into()))
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(200.0))
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_BODY))
                                        .line_height(px(24.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(sup.name.clone()),
                                )
                                .when_some(sup.notes.clone(), |col, notes| {
                                    col.child(
                                        div()
                                            .truncate()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(16.0))
                                            .text_color(p.text_muted)
                                            .child(notes),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .w(px(160.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(whatsapp),
                        )
                        .child(
                            div()
                                .w(px(196.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(email.to_string()),
                        )
                        .child(
                            div()
                                .w(px(104.0))
                                .flex_shrink_0()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .text_right()
                                .child(lead),
                        )
                        .child(
                            div()
                                .w(px(96.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .when(can_manage, |acts| {
                                    acts.child(render_button(
                                        p,
                                        ElementId::Name(format!("cat-edit-sup-{sup_id}").into()),
                                        None,
                                        "Editar",
                                        None,
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        false,
                                        cx.listener(move |this, _, window, cx| {
                                            this.edit_supplier(sup_id, cx);
                                            this.focus_handle.focus(window, cx);
                                        }),
                                    ))
                                }),
                        ),
                );
            }
        }
        render_table_shell(p, "catalog-suppliers-table").child(render_table_scroll_wrap(
            "catalog-suppliers-scroll",
            table_min_width_px(&sup_cols, 0.0),
            rows_wrap.into_any_element(),
        ))
    }

    fn render_item_modal(&self, p: WarehousePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.item_draft.editing_id.is_some() {
            "Editar artículo"
        } else {
            "Nuevo artículo"
        };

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
            kind_row = kind_row.child(render_filter_chip(
                p,
                slug,
                Some(slug.to_string()),
                label,
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_item_kind(kind, cx);
                }),
            ));
        }

        let mut unit_row = div().flex().flex_wrap().items_center().gap_1p5();
        for unit in [
            CountingUnit::Unit,
            CountingUnit::Box,
            CountingUnit::Pack,
            CountingUnit::Bottle,
            CountingUnit::Roll,
            CountingUnit::Set,
            CountingUnit::Kit,
            CountingUnit::Tray,
        ] {
            let active = self.item_draft.base_unit == unit;
            unit_row = unit_row.child(render_filter_chip(
                p,
                ElementId::Name(format!("item-unit-{unit:?}").into()),
                None,
                counting_unit_label(unit),
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_item_base_unit(unit, cx);
                }),
            ));
        }

        let mut sup_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(render_filter_chip(
                p,
                "item-sup-none",
                None,
                "Sin proveedor",
                self.item_draft.preferred_supplier_id.is_none(),
                cx.listener(|this, _, _, cx| {
                    this.set_item_preferred_supplier(None, cx);
                }),
            ));
        for sup in &self.data.suppliers {
            let sid = sup.id;
            sup_row = sup_row.child(render_filter_chip(
                p,
                ElementId::Name(format!("item-sup-{sid}").into()),
                None,
                sup.name.clone(),
                self.item_draft.preferred_supplier_id == Some(sid),
                cx.listener(move |this, _, _, cx| {
                    this.set_item_preferred_supplier(Some(sid), cx);
                }),
            ));
        }

        let mut loc_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1p5()
            .child(render_filter_chip(
                p,
                "item-loc-none",
                None,
                "Sin ubicación",
                self.item_draft.default_location_id.is_none(),
                cx.listener(|this, _, _, cx| {
                    this.set_item_default_location(None, cx);
                }),
            ));
        for loc in &self.data.locations {
            let lid = loc.id;
            loc_row = loc_row.child(render_filter_chip(
                p,
                ElementId::Name(format!("item-loc-{lid}").into()),
                None,
                loc.name.clone(),
                self.item_draft.default_location_id == Some(lid),
                cx.listener(move |this, _, _, cx| {
                    this.set_item_default_location(Some(lid), cx);
                }),
            ));
        }

        let mut asset_status_row = div().flex().flex_wrap().items_center().gap_1p5();
        for status in [
            AssetStatus::Operational,
            AssetStatus::Maintenance,
            AssetStatus::InSterilization,
            AssetStatus::Damaged,
            AssetStatus::Retired,
        ] {
            asset_status_row = asset_status_row.child(render_filter_chip(
                p,
                ElementId::Name(format!("item-asset-status-{status:?}").into()),
                None,
                asset_status_label(status),
                self.item_draft.asset_status == status,
                cx.listener(move |this, _, _, cx| {
                    this.set_asset_status(status, cx);
                }),
            ));
        }

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(field_group_label(p, "Tipo de artículo"))
            .child(kind_row)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(div().flex_1().min_w(px(220.0)).child(self.render_field_box(
                        p,
                        "item-field-name",
                        "Nombre *",
                        &self.item_draft.name,
                        "Ej. Guantes nitrilo",
                        CatalogFocusField::ItemName,
                        cx,
                    )))
                    .child(div().w(px(160.0)).child(self.render_field_box(
                        p,
                        "item-field-sku",
                        "SKU",
                        &self.item_draft.sku,
                        "GUA-01",
                        CatalogFocusField::ItemSku,
                        cx,
                    )))
                    .child(div().w(px(170.0)).child(self.render_field_box(
                        p,
                        "item-field-barcode",
                        "Código barras",
                        &self.item_draft.barcode,
                        "84100000",
                        CatalogFocusField::ItemBarcode,
                        cx,
                    )))
                    .child(div().flex_1().min_w(px(180.0)).child(self.render_field_box(
                        p,
                        "item-field-category",
                        "Categoría *",
                        &self.item_draft.category,
                        "General",
                        CatalogFocusField::ItemCategory,
                        cx,
                    )))
                    .child(div().w(px(140.0)).child(self.render_field_box(
                        p,
                        "item-field-min",
                        "Stock mínimo",
                        &self.item_draft.min_stock,
                        "1",
                        CatalogFocusField::ItemMinStock,
                        cx,
                    )))
                    .child(div().w(px(140.0)).child(self.render_field_box(
                        p,
                        "item-field-par",
                        "Nivel par",
                        &self.item_draft.par_level,
                        "5",
                        CatalogFocusField::ItemParLevel,
                        cx,
                    ))),
            )
            .child(field_group_label(p, "Unidad base de conteo"))
            .child(unit_row)
            .when(!self.data.suppliers.is_empty(), |el| {
                el.child(field_group_label(p, "Proveedor preferido"))
                    .child(sup_row)
            })
            .when(!self.data.locations.is_empty(), |el| {
                el.child(field_group_label(p, "Ubicación predeterminada"))
                    .child(loc_row)
            })
            .when(
                self.item_draft.item_kind == ItemKind::ExpirableConsumable,
                |el| {
                    el.child(render_banner(
                        p,
                        Some("fefo-expiry-hint".to_string()),
                        BannerTone::Warning,
                        IconName::Clock,
                        "Regla FEFO activa: todo ingreso positivo exigirá código de lote y fecha de caducidad.",
                    ))
                },
            )
            .when(self.item_draft.item_kind == ItemKind::ReusableAsset, |el| {
                el.child(
                    div()
                        .id("reusable-asset-fields")
                        .debug_selector(|| "reusable-asset-fields".to_string())
                        .p_3()
                        .rounded_sm()
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.elevated_bg)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(field_group_label(p, "Estado operativo del activo"))
                        .child(asset_status_row)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap_2()
                                .child(div().w(px(220.0)).child(self.render_field_box(
                                    p,
                                    "item-field-maint-date",
                                    "Próx. mantenimiento (AAAA-MM-DD)",
                                    &self.item_draft.next_maintenance_date,
                                    "2027-06-01",
                                    CatalogFocusField::ItemMaintenanceDate,
                                    cx,
                                )))
                                .child(div().flex_1().min_w(px(220.0)).child(
                                    self.render_field_box(
                                        p,
                                        "item-field-maint-notes",
                                        "Notas mantenimiento",
                                        &self.item_draft.maintenance_notes,
                                        "Calibración anual",
                                        CatalogFocusField::ItemMaintenanceNotes,
                                        cx,
                                    ),
                                )),
                        ),
                )
            })
            .child(field_group_label(p, "Presentaciones Multi-UOM (opcional)"))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_2()
                    .child(div().w(px(150.0)).child(self.render_field_box(
                        p,
                        "uom-field-code",
                        "UOM Código",
                        &self.item_draft.uom_code,
                        "CAJA10",
                        CatalogFocusField::UomCode,
                        cx,
                    )))
                    .child(div().flex_1().min_w(px(160.0)).child(self.render_field_box(
                        p,
                        "uom-field-label",
                        "Etiqueta UOM",
                        &self.item_draft.uom_label,
                        "Caja x10",
                        CatalogFocusField::UomLabel,
                        cx,
                    )))
                    .child(div().w(px(140.0)).child(self.render_field_box(
                        p,
                        "uom-field-factor",
                        "Factor base",
                        &self.item_draft.uom_factor,
                        "10",
                        CatalogFocusField::UomFactor,
                        cx,
                    )))
                    .child(render_button(
                        p,
                        "btn-add-uom",
                        Some("btn-add-uom".to_string()),
                        "Añadir UOM",
                        Some(IconName::Plus),
                        ButtonVariant::Secondary,
                        ButtonSize::Sm,
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.add_draft_uom(cx);
                        }),
                    )),
            )
            .when(!self.item_draft.uoms.is_empty(), |el| {
                let mut uom_list = div().flex().flex_wrap().gap_1p5();
                for (u_idx, uom) in self.item_draft.uoms.iter().enumerate() {
                    uom_list = uom_list.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(render_tech_tag(
                                p,
                                format!(
                                    "{} · {} (×{})",
                                    uom.uom_code, uom.uom_label, uom.factor_to_base
                                ),
                            ))
                            .child(render_button(
                                p,
                                ElementId::Name(format!("btn-remove-uom-{u_idx}").into()),
                                None,
                                "Quitar",
                                Some(IconName::X),
                                ButtonVariant::Ghost,
                                ButtonSize::Sm,
                                false,
                                cx.listener(move |this, _, _, cx| {
                                    this.remove_draft_uom(u_idx, cx);
                                }),
                            )),
                    );
                }
                el.child(uom_list)
            })
            .child(
                div().flex().items_center().child(render_button(
                    p,
                    "btn-pick-item-photo",
                    Some("btn-pick-item-photo".to_string()),
                    self.item_draft
                        .photo_label
                        .clone()
                        .unwrap_or_else(|| "Adjuntar foto del artículo".to_string()),
                    Some(IconName::Camera),
                    ButtonVariant::Secondary,
                    ButtonSize::Md,
                    false,
                    cx.listener(|this, _, window, cx| {
                        this.trigger_pick_photo(window, cx);
                    }),
                )),
            )
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "btn-cancel-item-modal",
                None,
                "Cancelar",
                Some(IconName::X),
                ButtonVariant::Secondary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, _, cx| {
                    this.close_modal(cx);
                }),
            ))
            .child(render_button(
                p,
                "btn-save-item",
                Some("btn-save-item".to_string()),
                "Guardar artículo",
                Some(IconName::Check),
                ButtonVariant::Primary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, window, cx| {
                    this.submit_item(window, cx);
                }),
            ))
            .into_any_element();

        render_modal(
            p,
            "catalog-item-modal",
            Some("catalog-item-modal".to_string()),
            title,
            Some("Completa los datos del catálogo; los campos de caducidad o mantenimiento se adaptan al tipo.".into()),
            760.0,
            body,
            footer,
            cx.listener(|this, _, _, cx| {
                this.close_modal(cx);
            }),
        )
    }

    fn render_location_modal(&self, p: WarehousePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.location_draft.editing_id.is_some() {
            "Editar ubicación"
        } else {
            "Nueva ubicación"
        };

        let mut type_row = div().flex().flex_wrap().gap_1p5();
        for loc_type in [
            LocationType::Warehouse,
            LocationType::Zone,
            LocationType::Aisle,
            LocationType::Rack,
            LocationType::Bin,
        ] {
            type_row = type_row.child(render_filter_chip(
                p,
                ElementId::Name(format!("loc-type-{loc_type:?}").into()),
                None,
                location_type_label(loc_type),
                self.location_draft.location_type == loc_type,
                cx.listener(move |this, _, _, cx| {
                    this.set_location_type(loc_type, cx);
                }),
            ));
        }

        let mut role_row = div().flex().flex_wrap().gap_1p5();
        for loc_role in [
            LocationRole::PickFace,
            LocationRole::Reserve,
            LocationRole::Dock,
            LocationRole::Quarantine,
            LocationRole::Transit,
        ] {
            role_row = role_row.child(render_filter_chip(
                p,
                ElementId::Name(format!("loc-role-{loc_role:?}").into()),
                None,
                location_role_label(loc_role),
                self.location_draft.location_role == loc_role,
                cx.listener(move |this, _, _, cx| {
                    this.set_location_role(loc_role, cx);
                }),
            ));
        }

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(div().flex_1().min_w(px(200.0)).child(self.render_field_box(
                        p,
                        "loc-field-name",
                        "Nombre ubicación *",
                        &self.location_draft.name,
                        "Pasillo C",
                        CatalogFocusField::LocationName,
                        cx,
                    )))
                    .child(div().w(px(170.0)).child(self.render_field_box(
                        p,
                        "loc-field-code",
                        "Código *",
                        &self.location_draft.code,
                        "PAS-C",
                        CatalogFocusField::LocationCode,
                        cx,
                    ))),
            )
            .child(field_group_label(p, "Tipo de espacio"))
            .child(type_row)
            .child(field_group_label(p, "Rol operativo"))
            .child(role_row)
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "btn-cancel-location-modal",
                None,
                "Cancelar",
                Some(IconName::X),
                ButtonVariant::Secondary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, _, cx| {
                    this.close_modal(cx);
                }),
            ))
            .child(render_button(
                p,
                "btn-save-location",
                Some("btn-save-location".to_string()),
                "Guardar ubicación",
                Some(IconName::Check),
                ButtonVariant::Primary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, window, cx| {
                    this.submit_location(window, cx);
                }),
            ))
            .into_any_element();

        render_modal(
            p,
            "catalog-location-modal",
            Some("catalog-location-modal".to_string()),
            title,
            Some("Define el nombre, código y función física dentro del almacén.".into()),
            580.0,
            body,
            footer,
            cx.listener(|this, _, _, cx| {
                this.close_modal(cx);
            }),
        )
    }

    fn render_supplier_modal(&self, p: WarehousePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.supplier_draft.editing_id.is_some() {
            "Editar proveedor"
        } else {
            "Nuevo proveedor"
        };

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(self.render_field_box(
                p,
                "sup-field-name",
                "Proveedor *",
                &self.supplier_draft.name,
                "Distribuidora Central",
                CatalogFocusField::SupplierName,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(div().w(px(140.0)).child(self.render_field_box(
                        p,
                        "sup-field-phone-code",
                        "Prefijo país",
                        &self.supplier_draft.phone_code,
                        "+34",
                        CatalogFocusField::SupplierPhoneCode,
                        cx,
                    )))
                    .child(div().flex_1().min_w(px(200.0)).child(self.render_field_box(
                        p,
                        "sup-field-phone",
                        "Teléfono WhatsApp",
                        &self.supplier_draft.phone,
                        "600112233",
                        CatalogFocusField::SupplierPhone,
                        cx,
                    ))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(div().flex_1().min_w(px(220.0)).child(self.render_field_box(
                        p,
                        "sup-field-email",
                        "Correo electrónico",
                        &self.supplier_draft.email,
                        "pedidos@distribuidora.com",
                        CatalogFocusField::SupplierEmail,
                        cx,
                    )))
                    .child(div().w(px(180.0)).child(self.render_field_box(
                        p,
                        "sup-field-lead",
                        "Plazo entrega (días)",
                        &self.supplier_draft.avg_lead_time_days,
                        "3",
                        CatalogFocusField::SupplierLeadTime,
                        cx,
                    ))),
            )
            .child(self.render_field_box(
                p,
                "sup-field-notes",
                "Notas y condiciones comerciales",
                &self.supplier_draft.notes,
                "Ej. Pedido mínimo 150 €, reparto martes y jueves...",
                CatalogFocusField::SupplierNotes,
                cx,
            ))
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "btn-cancel-supplier-modal",
                None,
                "Cancelar",
                Some(IconName::X),
                ButtonVariant::Secondary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, _, cx| {
                    this.close_modal(cx);
                }),
            ))
            .child(render_button(
                p,
                "btn-save-supplier",
                Some("btn-save-supplier".to_string()),
                "Guardar proveedor",
                Some(IconName::Check),
                ButtonVariant::Primary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, window, cx| {
                    this.submit_supplier(window, cx);
                }),
            ))
            .into_any_element();

        render_modal(
            p,
            "catalog-supplier-modal",
            Some("catalog-supplier-modal".to_string()),
            title,
            Some("Registra datos de contacto, correo, plazo medio de entrega y condiciones.".into()),
            640.0,
            body,
            footer,
            cx.listener(|this, _, _, cx| {
                this.close_modal(cx);
            }),
        )
    }
}

impl Focusable for CatalogView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for CatalogView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        let can_manage = self.data.permissions.can_manage();

        let mut tabs_row = div().flex().flex_wrap().items_center().gap_2();
        for (tab, slug, icon_name, label) in [
            (CatalogTab::Items, "cat-tab-items", IconName::Package, "Artículos"),
            (CatalogTab::Locations, "cat-tab-locations", IconName::MapPin, "Ubicaciones"),
            (CatalogTab::Suppliers, "cat-tab-suppliers", IconName::Buildings, "Proveedores"),
        ] {
            let active = self.active_tab == tab;
            tabs_row = tabs_row.child(render_segmented_tab(
                p,
                slug,
                Some(slug.to_string()),
                label,
                Some(icon_name),
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_active_tab(tab, cx);
                }),
            ));
        }

        let body = match self.active_tab {
            CatalogTab::Items => self.render_items_tab(p, can_manage, cx).into_any_element(),
            CatalogTab::Locations => self.render_locations_tab(p, can_manage, cx).into_any_element(),
            CatalogTab::Suppliers => self.render_suppliers_tab(p, can_manage, cx).into_any_element(),
        };

        let modal = match self.active_modal {
            Some(CatalogModal::Item) => Some(self.render_item_modal(p, cx).into_any_element()),
            Some(CatalogModal::Location) => {
                Some(self.render_location_modal(p, cx).into_any_element())
            }
            Some(CatalogModal::Supplier) => {
                Some(self.render_supplier_modal(p, cx).into_any_element())
            }
            None => None,
        };

        div()
            .id("catalog-view-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .size_full()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .text_color(p.text_primary)
            .child(
                div()
                    .id("catalog-view-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .child(render_page_header(
                        p,
                        "Catálogo del Almacén",
                        Some("Artículos, ubicaciones físicas y proveedores.".into()),
                        Some(tabs_row.into_any_element()),
                    ))
                    .when(!can_manage, |el| {
                        el.child(render_banner(
                            p,
                            None,
                            BannerTone::Info,
                            IconName::ShieldWarning,
                            "Modo solo lectura (requiere permiso inventory_manage para crear o editar registros).",
                        ))
                    })
                    .when(self.active_modal.is_none(), |el| {
                        el.when_some(self.feedback.clone(), |el2, msg| {
                            el2.child(render_feedback_banner(p, None, msg))
                        })
                    })
                    .child(self.render_summary_kpis(p, cx))
                    .child(self.render_toolbar(p, can_manage, cx))
                    .child(body),
            )
            .when_some(modal, |root, modal_el| root.child(modal_el))
    }
}

fn field_group_label(p: WarehousePalette, text: &'static str) -> impl IntoElement {
    div()
        .font_family(FONT_UI)
        .text_size(px(TYPE_CAPTION))
        .line_height(px(16.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(p.text_secondary)
        .child(text)
}

fn counting_unit_label(unit: CountingUnit) -> &'static str {
    match unit {
        CountingUnit::Unit => "Unidad (u.)",
        CountingUnit::Box => "Caja",
        CountingUnit::Pack => "Paquete",
        CountingUnit::Bottle => "Botella",
        CountingUnit::Roll => "Rollo",
        CountingUnit::Set => "Juego",
        CountingUnit::Kit => "Kit",
        CountingUnit::Tray => "Bandeja",
    }
}

fn asset_status_label(status: AssetStatus) -> &'static str {
    match status {
        AssetStatus::Operational => "Operativo",
        AssetStatus::Maintenance => "Mantenimiento",
        AssetStatus::Damaged => "Dañado",
        AssetStatus::Retired => "Retirado",
        AssetStatus::InSterilization => "Esterilización",
    }
}

fn location_type_label(loc_type: LocationType) -> &'static str {
    match loc_type {
        LocationType::Warehouse => "Almacén",
        LocationType::Zone => "Zona",
        LocationType::Aisle => "Pasillo",
        LocationType::Rack => "Estantería",
        LocationType::Bin => "Contenedor",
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
