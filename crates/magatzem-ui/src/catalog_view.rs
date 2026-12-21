use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{
    AssetStatus, CountingUnit, ItemKind, LocationRole, LocationType, UomUsageRole,
    WorkspacePermissions, WorkspaceRole,
};
use uuid::Uuid;

use crate::components::{
    BannerTone, ButtonSize, ButtonVariant, InputFilter, StatusTone, TableAlign, TableColumn,
    TextInput, TextInputStyle, ToastSink, emit_toast_deferred, infer_toast_tone,
    normalize_feedback_message, render_banner, render_button, render_copyable_text,
    render_empty_state, render_empty_state_with_action, render_feedback_banner, render_filter_chip,
    render_kpi_tile, render_modal, render_page_header, render_segmented_tab, render_status_badge,
    render_table_columns_header, render_table_scroll_wrap, render_table_shell, render_tech_tag,
    table_min_width_px,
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

struct CatalogInputs {
    search: Entity<TextInput>,
    item_name: Entity<TextInput>,
    item_sku: Entity<TextInput>,
    item_barcode: Entity<TextInput>,
    item_category: Entity<TextInput>,
    item_min_stock: Entity<TextInput>,
    item_par_level: Entity<TextInput>,
    item_maintenance_date: Entity<TextInput>,
    item_maintenance_notes: Entity<TextInput>,
    uom_code: Entity<TextInput>,
    uom_label: Entity<TextInput>,
    uom_factor: Entity<TextInput>,
    location_name: Entity<TextInput>,
    location_code: Entity<TextInput>,
    supplier_name: Entity<TextInput>,
    supplier_phone_code: Entity<TextInput>,
    supplier_phone: Entity<TextInput>,
    supplier_email: Entity<TextInput>,
    supplier_lead_time: Entity<TextInput>,
    supplier_notes: Entity<TextInput>,
}

/// Adaptive Catalog, Locations, Multi-UOM, and Suppliers workspace view with modal forms and multi-column tables.
pub struct CatalogView {
    focus_handle: FocusHandle,
    inputs: CatalogInputs,
    pending_focus: bool,
    data: CatalogData,
    active_tab: CatalogTab,
    active_modal: Option<CatalogModal>,
    host_renders_modals: bool,
    search_query: String,
    focus_field: CatalogFocusField,
    item_draft: ItemDraft,
    location_draft: LocationDraft,
    supplier_draft: SupplierDraft,
    pending_submit: Option<PendingCatalogSubmit>,
    feedback: Option<SharedString>,
    on_toast: Option<ToastSink>,
    on_save_item: Option<SaveCatalogItemHandler>,
    on_save_location: Option<SaveCatalogLocationHandler>,
    on_save_supplier: Option<SaveCatalogSupplierHandler>,
    on_pick_photo: Option<PickItemPhotoHandler>,
    on_open_item: Option<OpenItemFromCatalogHandler>,
}

impl CatalogView {
    #[must_use]
    pub fn new(data: CatalogData, cx: &mut Context<Self>) -> Self {
        let make_field = |id: &'static str,
                          label: &'static str,
                          placeholder: &'static str,
                          initial: &'static str,
                          filter: InputFilter,
                          max_len: Option<usize>,
                          sync: fn(&mut CatalogView, &App),
                          cx: &mut Context<Self>| {
            let weak = cx.weak_entity();
            cx.new(|cx| {
                let mut inp = TextInput::new(id, placeholder, cx)
                    .with_debug_selector(id)
                    .with_label(label)
                    .with_filter(filter)
                    .with_initial_value(initial)
                    .on_change(move |_text, _window, cx| {
                        let weak = weak.clone();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |this, cx| {
                                sync(this, cx);
                                cx.notify();
                            });
                        });
                    });
                if let Some(m) = max_len {
                    inp = inp.with_max_len(m);
                }
                inp
            })
        };

        let weak_search_change = cx.weak_entity();
        let weak_search_clear = cx.weak_entity();
        let search = cx.new(|cx| {
            TextInput::new(
                "catalog-search-input",
                "Buscar artículo por nombre, SKU, código o categoría...",
                cx,
            )
            .with_debug_selector("catalog-search-input")
            .with_style(TextInputStyle::Search {
                embedded: false,
                show_hid_badge: false,
            })
            .on_change(move |_text, _window, cx| {
                let weak = weak_search_change.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.search_query = this.inputs.search.read(cx).value().to_string();
                        cx.notify();
                    });
                });
            })
            .on_clear(move |_window, cx| {
                let weak = weak_search_clear.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.search_query = this.inputs.search.read(cx).value().to_string();
                        cx.notify();
                    });
                });
            })
        });

        let phone_code_filter = InputFilter::Custom(Rc::new(|c| c.is_ascii_digit() || c == '+'));
        let inputs = CatalogInputs {
            search,
            item_name: make_field(
                "item-field-name",
                "Nombre *",
                "Ej. Guantes nitrilo",
                "",
                InputFilter::Any,
                None,
                |v, cx| v.item_draft.name = v.inputs.item_name.read(cx).value().to_string(),
                cx,
            ),
            item_sku: make_field(
                "item-field-sku",
                "SKU",
                "GUA-01",
                "",
                InputFilter::Any,
                None,
                |v, cx| v.item_draft.sku = v.inputs.item_sku.read(cx).value().to_string(),
                cx,
            ),
            item_barcode: make_field(
                "item-field-barcode",
                "Código barras",
                "84100000",
                "",
                InputFilter::Any,
                None,
                |v, cx| v.item_draft.barcode = v.inputs.item_barcode.read(cx).value().to_string(),
                cx,
            ),
            item_category: make_field(
                "item-field-category",
                "Categoría *",
                "General",
                "General",
                InputFilter::Any,
                None,
                |v, cx| v.item_draft.category = v.inputs.item_category.read(cx).value().to_string(),
                cx,
            ),
            item_min_stock: make_field(
                "item-field-min",
                "Stock mínimo",
                "1",
                "1",
                InputFilter::Integer,
                None,
                |v, cx| {
                    v.item_draft.min_stock = v.inputs.item_min_stock.read(cx).value().to_string()
                },
                cx,
            ),
            item_par_level: make_field(
                "item-field-par",
                "Nivel par",
                "5",
                "5",
                InputFilter::Integer,
                None,
                |v, cx| {
                    v.item_draft.par_level = v.inputs.item_par_level.read(cx).value().to_string()
                },
                cx,
            ),
            item_maintenance_date: make_field(
                "item-field-maint-date",
                "Próx. mantenimiento (AAAA-MM-DD)",
                "2027-06-01",
                "",
                InputFilter::DateIso,
                Some(10),
                |v, cx| {
                    v.item_draft.next_maintenance_date =
                        v.inputs.item_maintenance_date.read(cx).value().to_string()
                },
                cx,
            ),
            item_maintenance_notes: make_field(
                "item-field-maint-notes",
                "Notas mantenimiento",
                "Calibración anual",
                "",
                InputFilter::Any,
                None,
                |v, cx| {
                    v.item_draft.maintenance_notes =
                        v.inputs.item_maintenance_notes.read(cx).value().to_string()
                },
                cx,
            ),
            uom_code: make_field(
                "uom-field-code",
                "UOM Código",
                "CAJA10",
                "",
                InputFilter::Any,
                None,
                |v, cx| v.item_draft.uom_code = v.inputs.uom_code.read(cx).value().to_string(),
                cx,
            ),
            uom_label: make_field(
                "uom-field-label",
                "Etiqueta UOM",
                "Caja x10",
                "",
                InputFilter::Any,
                None,
                |v, cx| v.item_draft.uom_label = v.inputs.uom_label.read(cx).value().to_string(),
                cx,
            ),
            uom_factor: make_field(
                "uom-field-factor",
                "Factor base",
                "10",
                "10",
                InputFilter::Integer,
                None,
                |v, cx| v.item_draft.uom_factor = v.inputs.uom_factor.read(cx).value().to_string(),
                cx,
            ),
            location_name: make_field(
                "loc-field-name",
                "Nombre ubicación *",
                "Pasillo C",
                "",
                InputFilter::Any,
                None,
                |v, cx| {
                    v.location_draft.name = v.inputs.location_name.read(cx).value().to_string()
                },
                cx,
            ),
            location_code: make_field(
                "loc-field-code",
                "Código *",
                "PAS-C",
                "",
                InputFilter::Any,
                None,
                |v, cx| {
                    v.location_draft.code = v.inputs.location_code.read(cx).value().to_string()
                },
                cx,
            ),
            supplier_name: make_field(
                "sup-field-name",
                "Proveedor *",
                "Distribuidora Central",
                "",
                InputFilter::Any,
                None,
                |v, cx| {
                    v.supplier_draft.name = v.inputs.supplier_name.read(cx).value().to_string()
                },
                cx,
            ),
            supplier_phone_code: make_field(
                "sup-field-phone-code",
                "Prefijo país",
                "+34",
                "",
                phone_code_filter,
                None,
                |v, cx| {
                    v.supplier_draft.phone_code =
                        v.inputs.supplier_phone_code.read(cx).value().to_string()
                },
                cx,
            ),
            supplier_phone: make_field(
                "sup-field-phone",
                "Teléfono WhatsApp",
                "600112233",
                "",
                InputFilter::Any,
                None,
                |v, cx| {
                    v.supplier_draft.phone = v.inputs.supplier_phone.read(cx).value().to_string()
                },
                cx,
            ),
            supplier_email: make_field(
                "sup-field-email",
                "Correo electrónico",
                "pedidos@distribuidora.com",
                "",
                InputFilter::Any,
                None,
                |v, cx| {
                    v.supplier_draft.email = v.inputs.supplier_email.read(cx).value().to_string()
                },
                cx,
            ),
            supplier_lead_time: make_field(
                "sup-field-lead",
                "Plazo entrega (días)",
                "3",
                "",
                InputFilter::Integer,
                None,
                |v, cx| {
                    v.supplier_draft.avg_lead_time_days =
                        v.inputs.supplier_lead_time.read(cx).value().to_string()
                },
                cx,
            ),
            supplier_notes: make_field(
                "sup-field-notes",
                "Notas y condiciones comerciales",
                "Ej. Pedido mínimo 150 €, reparto martes y jueves...",
                "",
                InputFilter::Any,
                None,
                |v, cx| {
                    v.supplier_draft.notes = v.inputs.supplier_notes.read(cx).value().to_string()
                },
                cx,
            ),
        };

        Self {
            focus_handle: cx.focus_handle(),
            inputs,
            pending_focus: false,
            data,
            active_tab: CatalogTab::Items,
            active_modal: None,
            host_renders_modals: false,
            search_query: String::new(),
            focus_field: CatalogFocusField::None,
            item_draft: ItemDraft::default(),
            location_draft: LocationDraft::default(),
            supplier_draft: SupplierDraft::default(),
            pending_submit: None,
            feedback: None,
            on_toast: None,
            on_save_item: None,
            on_save_location: None,
            on_save_supplier: None,
            on_pick_photo: None,
            on_open_item: None,
        }
    }

    #[must_use]
    pub fn with_host_renders_modals(mut self, enabled: bool) -> Self {
        self.host_renders_modals = enabled;
        self
    }

    #[must_use]
    pub fn with_toast_sink(mut self, sink: ToastSink) -> Self {
        self.on_toast = Some(sink);
        self
    }

    /// Renders the currently open modal wrapped in a full-viewport overlay container for host-level mounting.
    pub fn render_active_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = active_palette(cx);
        let modal_el = match self.active_modal {
            Some(CatalogModal::Item) => self.render_item_modal(p, cx).into_any_element(),
            Some(CatalogModal::Location) => self.render_location_modal(p, cx).into_any_element(),
            Some(CatalogModal::Supplier) => self.render_supplier_modal(p, cx).into_any_element(),
            None => return None,
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .on_key_down(cx.listener(Self::handle_key_down))
                .child(modal_el)
                .into_any_element(),
        )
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
            self.inputs
                .search
                .update(cx, |i, cx| i.set_value("", None, cx));
        }
        self.active_tab = tab;
        let search_placeholder = match tab {
            CatalogTab::Items => "Buscar artículo por nombre, SKU, código o categoría...",
            CatalogTab::Locations => "Buscar ubicación por nombre o código...",
            CatalogTab::Suppliers => "Buscar proveedor por nombre, teléfono, correo o notas...",
        };
        self.inputs
            .search
            .update(cx, |i, cx| i.set_placeholder(search_placeholder, cx));
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    pub fn set_search_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        let q = query.into();
        self.search_query = q.clone();
        self.inputs
            .search
            .update(cx, |i, cx| i.set_value(q, None, cx));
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
        self.sync_inputs_from_drafts(cx);
        self.active_modal = Some(CatalogModal::Item);
        self.focus_field = CatalogFocusField::ItemName;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    pub fn open_new_location_modal(&mut self, cx: &mut Context<Self>) {
        self.active_tab = CatalogTab::Locations;
        self.location_draft = LocationDraft::default();
        self.sync_inputs_from_drafts(cx);
        self.active_modal = Some(CatalogModal::Location);
        self.focus_field = CatalogFocusField::LocationName;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    pub fn open_new_supplier_modal(&mut self, cx: &mut Context<Self>) {
        self.active_tab = CatalogTab::Suppliers;
        self.supplier_draft = SupplierDraft::default();
        self.sync_inputs_from_drafts(cx);
        self.active_modal = Some(CatalogModal::Supplier);
        self.focus_field = CatalogFocusField::SupplierName;
        self.pending_focus = true;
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
        self.sync_inputs_from_drafts(cx);
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
        self.pending_focus = true;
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
            self.sync_inputs_from_drafts(cx);
            self.pending_focus = true;
        }
        self.set_feedback(Some(error), cx);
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
        self.pending_focus = true;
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
            self.inputs
                .item_maintenance_notes
                .update(cx, |i, cx| i.set_value("", None, cx));
            self.inputs
                .item_maintenance_date
                .update(cx, |i, cx| i.set_value("", None, cx));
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
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para adjuntar fotografía.".into()),
                cx,
            );
            return false;
        }
        if let Some(handler) = self.on_pick_photo.clone() {
            handler(window, cx);
            return true;
        }
        false
    }

    pub fn set_feedback(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        let normalized = normalize_feedback_message(message);
        self.feedback = normalized.clone();
        if self.active_modal.is_none()
            && let Some(msg) = normalized
        {
            emit_toast_deferred(
                self.on_toast.as_ref(),
                infer_toast_tone(msg.as_ref()),
                msg.as_ref(),
                cx,
            );
        }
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
            self.pending_focus = true;
            self.sync_inputs_from_drafts(cx);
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
            self.pending_focus = true;
            self.sync_inputs_from_drafts(cx);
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
            self.pending_focus = true;
            self.sync_inputs_from_drafts(cx);
            self.feedback = None;
            cx.notify();
        }
    }

    pub fn add_draft_uom(&mut self, cx: &mut Context<Self>) -> bool {
        self.flush_inputs_to_drafts(cx);
        let code = self.item_draft.uom_code.trim().to_string();
        let label = self.item_draft.uom_label.trim().to_string();
        if code.is_empty() || label.is_empty() {
            self.set_feedback(
                Some("Código y etiqueta de presentación UOM son obligatorios.".into()),
                cx,
            );
            return false;
        }
        let Ok(factor) = self.item_draft.uom_factor.trim().parse::<u32>() else {
            self.set_feedback(
                Some("El factor a unidad base debe ser un entero positivo.".into()),
                cx,
            );
            return false;
        };
        if factor == 0 {
            self.set_feedback(
                Some("El factor a unidad base debe ser mayor que 0.".into()),
                cx,
            );
            return false;
        }
        if self
            .item_draft
            .uoms
            .iter()
            .any(|u| u.uom_code.eq_ignore_ascii_case(&code))
        {
            self.set_feedback(Some(format!("Ya existe una UOM con código '{code}'.").into()), cx);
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
        self.inputs
            .uom_code
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.inputs
            .uom_label
            .update(cx, |i, cx| i.set_value("", None, cx));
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
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para crear o editar artículos.".into()),
                cx,
            );
            return false;
        }
        self.flush_inputs_to_drafts(cx);
        let name = self.item_draft.name.trim().to_string();
        let category = self.item_draft.category.trim().to_string();
        if name.is_empty() || category.is_empty() {
            self.set_feedback(
                Some("Nombre y categoría del artículo son obligatorios.".into()),
                cx,
            );
            return false;
        }
        let Ok(min_stock) = self.item_draft.min_stock.trim().parse::<u32>() else {
            self.set_feedback(
                Some("El stock mínimo debe ser un entero >= 0.".into()),
                cx,
            );
            return false;
        };
        let Ok(par_level) = self.item_draft.par_level.trim().parse::<u32>() else {
            self.set_feedback(
                Some("El nivel par debe ser un entero >= mínimo.".into()),
                cx,
            );
            return false;
        };
        if par_level < min_stock {
            self.set_feedback(
                Some("El nivel par debe ser mayor o igual al stock mínimo.".into()),
                cx,
            );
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
        self.sync_inputs_from_drafts(cx);
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
        self.pending_focus = true;
        cx.notify();

        if let Some(handler) = self.on_save_item.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn submit_location(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para editar ubicaciones.".into()),
                cx,
            );
            return false;
        }
        self.flush_inputs_to_drafts(cx);
        let name = self.location_draft.name.trim().to_string();
        let code = self.location_draft.code.trim().to_string();
        if name.is_empty() || code.is_empty() {
            self.set_feedback(
                Some("Nombre y código de ubicación son obligatorios.".into()),
                cx,
            );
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
        self.sync_inputs_from_drafts(cx);
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
        self.pending_focus = true;
        cx.notify();

        if let Some(handler) = self.on_save_location.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn submit_supplier(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para editar proveedores.".into()),
                cx,
            );
            return false;
        }
        self.flush_inputs_to_drafts(cx);
        let name = self.supplier_draft.name.trim().to_string();
        if name.is_empty() {
            self.set_feedback(Some("El nombre del proveedor es obligatorio.".into()), cx);
            return false;
        }
        let lead_time = if self.supplier_draft.avg_lead_time_days.trim().is_empty() {
            None
        } else {
            let Ok(days) = self.supplier_draft.avg_lead_time_days.trim().parse::<i32>() else {
                self.set_feedback(
                    Some("El plazo de entrega debe ser un entero >= 0.".into()),
                    cx,
                );
                return false;
            };
            if days < 0 {
                self.set_feedback(Some("El plazo de entrega debe ser >= 0 días.".into()), cx);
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
        self.sync_inputs_from_drafts(cx);
        self.active_modal = None;
        self.focus_field = CatalogFocusField::None;
        self.pending_focus = true;
        cx.notify();

        if let Some(handler) = self.on_save_supplier.clone() {
            handler(req, window, cx);
        }
        true
    }

    fn sync_inputs_from_drafts(&self, cx: &mut Context<Self>) {
        let s = &self.search_query;
        self.inputs
            .search
            .update(cx, |i, cx| i.set_value(s.clone(), None, cx));
        self.inputs
            .item_name
            .update(cx, |i, cx| i.set_value(self.item_draft.name.clone(), None, cx));
        self.inputs
            .item_sku
            .update(cx, |i, cx| i.set_value(self.item_draft.sku.clone(), None, cx));
        self.inputs
            .item_barcode
            .update(cx, |i, cx| i.set_value(self.item_draft.barcode.clone(), None, cx));
        self.inputs
            .item_category
            .update(cx, |i, cx| i.set_value(self.item_draft.category.clone(), None, cx));
        self.inputs
            .item_min_stock
            .update(cx, |i, cx| i.set_value(self.item_draft.min_stock.clone(), None, cx));
        self.inputs
            .item_par_level
            .update(cx, |i, cx| i.set_value(self.item_draft.par_level.clone(), None, cx));
        self.inputs.item_maintenance_date.update(cx, |i, cx| {
            i.set_value(self.item_draft.next_maintenance_date.clone(), None, cx)
        });
        self.inputs.item_maintenance_notes.update(cx, |i, cx| {
            i.set_value(self.item_draft.maintenance_notes.clone(), None, cx)
        });
        self.inputs
            .uom_code
            .update(cx, |i, cx| i.set_value(self.item_draft.uom_code.clone(), None, cx));
        self.inputs
            .uom_label
            .update(cx, |i, cx| i.set_value(self.item_draft.uom_label.clone(), None, cx));
        self.inputs
            .uom_factor
            .update(cx, |i, cx| i.set_value(self.item_draft.uom_factor.clone(), None, cx));
        self.inputs.location_name.update(cx, |i, cx| {
            i.set_value(self.location_draft.name.clone(), None, cx)
        });
        self.inputs.location_code.update(cx, |i, cx| {
            i.set_value(self.location_draft.code.clone(), None, cx)
        });
        self.inputs.supplier_name.update(cx, |i, cx| {
            i.set_value(self.supplier_draft.name.clone(), None, cx)
        });
        self.inputs.supplier_phone_code.update(cx, |i, cx| {
            i.set_value(self.supplier_draft.phone_code.clone(), None, cx)
        });
        self.inputs.supplier_phone.update(cx, |i, cx| {
            i.set_value(self.supplier_draft.phone.clone(), None, cx)
        });
        self.inputs.supplier_email.update(cx, |i, cx| {
            i.set_value(self.supplier_draft.email.clone(), None, cx)
        });
        self.inputs.supplier_lead_time.update(cx, |i, cx| {
            i.set_value(self.supplier_draft.avg_lead_time_days.clone(), None, cx)
        });
        self.inputs.supplier_notes.update(cx, |i, cx| {
            i.set_value(self.supplier_draft.notes.clone(), None, cx)
        });
    }

    fn flush_inputs_to_drafts(&mut self, cx: &App) {
        self.search_query = self.inputs.search.read(cx).value().to_string();
        self.item_draft.name = self.inputs.item_name.read(cx).value().to_string();
        self.item_draft.sku = self.inputs.item_sku.read(cx).value().to_string();
        self.item_draft.barcode = self.inputs.item_barcode.read(cx).value().to_string();
        self.item_draft.category = self.inputs.item_category.read(cx).value().to_string();
        self.item_draft.min_stock = self.inputs.item_min_stock.read(cx).value().to_string();
        self.item_draft.par_level = self.inputs.item_par_level.read(cx).value().to_string();
        self.item_draft.next_maintenance_date =
            self.inputs.item_maintenance_date.read(cx).value().to_string();
        self.item_draft.maintenance_notes = self
            .inputs
            .item_maintenance_notes
            .read(cx)
            .value()
            .to_string();
        self.item_draft.uom_code = self.inputs.uom_code.read(cx).value().to_string();
        self.item_draft.uom_label = self.inputs.uom_label.read(cx).value().to_string();
        self.item_draft.uom_factor = self.inputs.uom_factor.read(cx).value().to_string();
        self.location_draft.name = self.inputs.location_name.read(cx).value().to_string();
        self.location_draft.code = self.inputs.location_code.read(cx).value().to_string();
        self.supplier_draft.name = self.inputs.supplier_name.read(cx).value().to_string();
        self.supplier_draft.phone_code =
            self.inputs.supplier_phone_code.read(cx).value().to_string();
        self.supplier_draft.phone = self.inputs.supplier_phone.read(cx).value().to_string();
        self.supplier_draft.email = self.inputs.supplier_email.read(cx).value().to_string();
        self.supplier_draft.avg_lead_time_days =
            self.inputs.supplier_lead_time.read(cx).value().to_string();
        self.supplier_draft.notes = self.inputs.supplier_notes.read(cx).value().to_string();
    }

    fn focus_handle_for_field(&self, field: CatalogFocusField, cx: &App) -> FocusHandle {
        match field {
            CatalogFocusField::None => self.focus_handle.clone(),
            CatalogFocusField::Search => self.inputs.search.focus_handle(cx),
            CatalogFocusField::ItemName => self.inputs.item_name.focus_handle(cx),
            CatalogFocusField::ItemSku => self.inputs.item_sku.focus_handle(cx),
            CatalogFocusField::ItemBarcode => self.inputs.item_barcode.focus_handle(cx),
            CatalogFocusField::ItemCategory => self.inputs.item_category.focus_handle(cx),
            CatalogFocusField::ItemMinStock => self.inputs.item_min_stock.focus_handle(cx),
            CatalogFocusField::ItemParLevel => self.inputs.item_par_level.focus_handle(cx),
            CatalogFocusField::ItemMaintenanceDate => {
                self.inputs.item_maintenance_date.focus_handle(cx)
            }
            CatalogFocusField::ItemMaintenanceNotes => {
                self.inputs.item_maintenance_notes.focus_handle(cx)
            }
            CatalogFocusField::UomCode => self.inputs.uom_code.focus_handle(cx),
            CatalogFocusField::UomLabel => self.inputs.uom_label.focus_handle(cx),
            CatalogFocusField::UomFactor => self.inputs.uom_factor.focus_handle(cx),
            CatalogFocusField::LocationName => self.inputs.location_name.focus_handle(cx),
            CatalogFocusField::LocationCode => self.inputs.location_code.focus_handle(cx),
            CatalogFocusField::SupplierName => self.inputs.supplier_name.focus_handle(cx),
            CatalogFocusField::SupplierPhoneCode => {
                self.inputs.supplier_phone_code.focus_handle(cx)
            }
            CatalogFocusField::SupplierPhone => self.inputs.supplier_phone.focus_handle(cx),
            CatalogFocusField::SupplierEmail => self.inputs.supplier_email.focus_handle(cx),
            CatalogFocusField::SupplierLeadTime => self.inputs.supplier_lead_time.focus_handle(cx),
            CatalogFocusField::SupplierNotes => self.inputs.supplier_notes.focus_handle(cx),
        }
    }

    fn focused_field_from_window(&self, window: &Window, cx: &App) -> CatalogFocusField {
        let pairs = [
            (CatalogFocusField::Search, &self.inputs.search),
            (CatalogFocusField::ItemName, &self.inputs.item_name),
            (CatalogFocusField::ItemSku, &self.inputs.item_sku),
            (CatalogFocusField::ItemBarcode, &self.inputs.item_barcode),
            (CatalogFocusField::ItemCategory, &self.inputs.item_category),
            (CatalogFocusField::ItemMinStock, &self.inputs.item_min_stock),
            (CatalogFocusField::ItemParLevel, &self.inputs.item_par_level),
            (
                CatalogFocusField::ItemMaintenanceDate,
                &self.inputs.item_maintenance_date,
            ),
            (
                CatalogFocusField::ItemMaintenanceNotes,
                &self.inputs.item_maintenance_notes,
            ),
            (CatalogFocusField::UomCode, &self.inputs.uom_code),
            (CatalogFocusField::UomLabel, &self.inputs.uom_label),
            (CatalogFocusField::UomFactor, &self.inputs.uom_factor),
            (CatalogFocusField::LocationName, &self.inputs.location_name),
            (CatalogFocusField::LocationCode, &self.inputs.location_code),
            (CatalogFocusField::SupplierName, &self.inputs.supplier_name),
            (
                CatalogFocusField::SupplierPhoneCode,
                &self.inputs.supplier_phone_code,
            ),
            (
                CatalogFocusField::SupplierPhone,
                &self.inputs.supplier_phone,
            ),
            (
                CatalogFocusField::SupplierEmail,
                &self.inputs.supplier_email,
            ),
            (
                CatalogFocusField::SupplierLeadTime,
                &self.inputs.supplier_lead_time,
            ),
            (
                CatalogFocusField::SupplierNotes,
                &self.inputs.supplier_notes,
            ),
        ];
        pairs
            .into_iter()
            .find_map(|(field, ent)| ent.read(cx).is_focused(window).then_some(field))
            .unwrap_or(self.focus_field)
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
            } else if self.inputs.search.read(cx).is_focused(window)
                || self.focus_field == CatalogFocusField::Search
            {
                self.search_query.clear();
                self.inputs
                    .search
                    .update(cx, |i, cx| i.set_value("", Some(window), cx));
                self.focus_field = CatalogFocusField::None;
                self.pending_focus = true;
                cx.notify();
            } else {
                self.focus_field = CatalogFocusField::None;
                self.pending_focus = true;
                cx.notify();
            }
            cx.stop_propagation();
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
            let current = self.focused_field_from_window(window, cx);
            let pos = fields.iter().position(|f| *f == current);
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
            let fh = self.focus_handle_for_field(self.focus_field, cx);
            window.focus(&fh, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("enter")
            && let Some(modal) = self.active_modal
        {
            let current = self.focused_field_from_window(window, cx);
            match modal {
                CatalogModal::Item => {
                    if matches!(
                        current,
                        CatalogFocusField::UomCode
                            | CatalogFocusField::UomLabel
                            | CatalogFocusField::UomFactor
                    ) {
                        self.add_draft_uom(cx);
                    } else {
                        self.submit_item(window, cx);
                    }
                }
                CatalogModal::Location => {
                    self.submit_location(window, cx);
                }
                CatalogModal::Supplier => {
                    self.submit_supplier(window, cx);
                }
            }
            cx.stop_propagation();
        }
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
        let (cta_id, cta_label) = match self.active_tab {
            CatalogTab::Items => ("btn-new-item", "Nuevo artículo"),
            CatalogTab::Locations => ("btn-new-location", "Nueva ubicación"),
            CatalogTab::Suppliers => ("btn-new-supplier", "Nuevo proveedor"),
        };

        div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .child(div().flex_1().min_w(px(260.0)).child(self.inputs.search.clone()))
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
            TableColumn::fixed("SKU", 148.0, TableAlign::Left),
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
                                .w(px(148.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(match item.sku.as_deref().filter(|s| !s.trim().is_empty()) {
                                    Some(sku) => render_copyable_text(
                                        p,
                                        ElementId::Name(format!("cat-sku-{item_id}").into()),
                                        sku.to_string(),
                                        cx.listener(|this, val: &str, _, cx| {
                                            this.set_feedback(
                                                Some(format!("SKU copiado: {val}").into()),
                                                cx,
                                            );
                                        }),
                                    )
                                    .into_any_element(),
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
            TableColumn::fixed("CÓDIGO", 148.0, TableAlign::Left),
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
                                .w(px(148.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .child(render_copyable_text(
                                    p,
                                    ElementId::Name(format!("cat-loc-code-{loc_id}").into()),
                                    loc.code.clone(),
                                    cx.listener(|this, val: &str, _, cx| {
                                        this.set_feedback(
                                            Some(format!("Código copiado: {val}").into()),
                                            cx,
                                        );
                                    }),
                                )),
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
                    .child(div().flex_1().min_w(px(220.0)).child(self.inputs.item_name.clone()))
                    .child(div().w(px(160.0)).child(self.inputs.item_sku.clone()))
                    .child(div().w(px(170.0)).child(self.inputs.item_barcode.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .child(self.inputs.item_category.clone()),
                    )
                    .child(div().w(px(140.0)).child(self.inputs.item_min_stock.clone()))
                    .child(div().w(px(140.0)).child(self.inputs.item_par_level.clone())),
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
                                .child(
                                    div()
                                        .w(px(220.0))
                                        .child(self.inputs.item_maintenance_date.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(220.0))
                                        .child(self.inputs.item_maintenance_notes.clone()),
                                ),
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
                    .child(div().w(px(150.0)).child(self.inputs.uom_code.clone()))
                    .child(div().flex_1().min_w(px(160.0)).child(self.inputs.uom_label.clone()))
                    .child(div().w(px(140.0)).child(self.inputs.uom_factor.clone()))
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
            LocationType::Level,
            LocationType::Position,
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
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .child(self.inputs.location_name.clone()),
                    )
                    .child(div().w(px(170.0)).child(self.inputs.location_code.clone())),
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
            .child(self.inputs.supplier_name.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .w(px(140.0))
                            .child(self.inputs.supplier_phone_code.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .child(self.inputs.supplier_phone.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(self.inputs.supplier_email.clone()),
                    )
                    .child(
                        div()
                            .w(px(180.0))
                            .child(self.inputs.supplier_lead_time.clone()),
                    ),
            )
            .child(self.inputs.supplier_notes.clone())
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus {
            self.pending_focus = false;
            let fh = self.focus_handle_for_field(self.focus_field, cx);
            window.focus(&fh, cx);
        }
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

        let modal = if self.host_renders_modals {
            None
        } else {
            match self.active_modal {
                Some(CatalogModal::Item) => Some(self.render_item_modal(p, cx).into_any_element()),
                Some(CatalogModal::Location) => {
                    Some(self.render_location_modal(p, cx).into_any_element())
                }
                Some(CatalogModal::Supplier) => {
                    Some(self.render_supplier_modal(p, cx).into_any_element())
                }
                None => None,
            }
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
                    .when(self.active_modal.is_none() && self.on_toast.is_none(), |el| {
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
        LocationType::Level => "Nivel",
        LocationType::Position => "Posición",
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
