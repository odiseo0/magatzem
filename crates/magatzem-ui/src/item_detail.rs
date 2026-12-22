use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, AppContext, Context, ElementId, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ObjectFit, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, px,
};
use magatzem_core::{
    AssetStatus, BatchStatus, CaptureMethod, ExpiryBand, ItemKind, MovementKind, RfidTagStatus,
    RfidTagType, RfidTargetType, WorkspacePermissions,
};
use uuid::Uuid;

use crate::catalog_view::CatalogItemVm;
use crate::components::batch_intake_modal::is_valid_iso_calendar_date;
use crate::components::{
    ButtonSize, ButtonVariant, ComboboxOption, InputFilter, PageSizeChangeHandler, PaginationState,
    SearchableCombobox, StatusTone, TableAlign, TableColumn, TextInput, ToastSink,
    emit_toast_deferred, infer_toast_tone, normalize_feedback_message, render_button,
    render_copyable_text, render_empty_state, render_feedback_banner, render_kpi_tile,
    render_modal, render_page_header, render_section_panel, render_section_panel_flush,
    render_status_badge, render_table_columns_header, render_table_pagination,
    render_table_scroll_wrap, render_tech_tag, table_min_width_px,
};
use crate::dashboard::unit_label_es;
use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::{IconName, icon};
use crate::theme::{
    TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEADING, WarehousePalette, active_palette, tabular_nums,
};

/// Active modal dialog inside [`ItemDetailView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemDetailModal {
    Transfer,
    BatchIntake,
    Quarantine { batch_id: Uuid, version: i64 },
}

/// Explicit keyboard target preventing text edits inside Ficha from triggering global shortcuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ItemDetailFocusField {
    #[default]
    None,
    TransferQty,
    TransferReason,
    BatchCode,
    BatchExpiresAt,
    BatchQty,
    BatchReason,
    QuarantineReason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemDetailLocationBalanceVm {
    pub location_id: Uuid,
    pub location_name: String,
    pub accepted_qty: u32,
    pub pending_delta: i64,
    pub folded_qty: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemDetailBatchVm {
    pub id: Option<Uuid>,
    pub pending_operation_id: Option<Uuid>,
    pub location_id: Uuid,
    pub location_name: String,
    pub batch_code: String,
    pub expires_at: String,
    pub qty_remaining: u32,
    pub status: BatchStatus,
    pub quarantine_reason: Option<String>,
    pub expiry_band: ExpiryBand,
    pub version: i64,
    pub is_pending_sync: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemDetailMovementVm {
    pub location_name: String,
    pub target_location_name: Option<String>,
    pub movement_kind: MovementKind,
    pub capture_method: CaptureMethod,
    pub qty_delta: i32,
    pub reason: Option<String>,
    pub occurred_at: String,
    pub is_pending_sync: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemDetailRfidTagVm {
    pub id: Uuid,
    pub epc: String,
    pub tag_type: RfidTagType,
    pub target_type: RfidTargetType,
    pub status: RfidTagStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemDetailData {
    pub item: CatalogItemVm,
    pub permissions: WorkspacePermissions,
    pub photo_local_path: Option<String>,
    pub default_location_name: Option<String>,
    pub preferred_supplier_name: Option<String>,
    pub item_notes: Option<String>,
    pub pack_size_note: Option<String>,
    pub total_folded_qty: u32,
    pub all_locations: Vec<(Uuid, String)>,
    pub balances: Vec<ItemDetailLocationBalanceVm>,
    pub batches: Vec<ItemDetailBatchVm>,
    pub movements: Vec<ItemDetailMovementVm>,
    pub rfid_tags: Vec<ItemDetailRfidTagVm>,
}

/// Request to transfer stock between locations (`movementKind = "transfer_out"` + `targetLocationId`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferOutRequest {
    pub item_id: Uuid,
    pub source_location_id: Uuid,
    pub target_location_id: Uuid,
    pub qty: u32,
    pub reason: Option<String>,
}

/// Request to intake a new expirable batch (`purchase_in` + `batchCode` + `expiresAt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchIntakeRequest {
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub qty: u32,
    pub batch_code: String,
    pub expires_at: String,
    pub reason: Option<String>,
}

/// Request to quarantine an active batch with a mandatory reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuarantineBatchRequest {
    pub item_id: Uuid,
    pub batch_id: Uuid,
    pub expected_version: i64,
    pub reason: String,
}

/// Request to release a quarantined batch back to active.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReleaseBatchRequest {
    pub item_id: Uuid,
    pub batch_id: Uuid,
    pub expected_version: i64,
}

pub type TransferOutHandler =
    Arc<dyn Fn(TransferOutRequest, &mut Window, &mut App) + Send + Sync>;
pub type BatchIntakeHandler =
    Arc<dyn Fn(BatchIntakeRequest, &mut Window, &mut App) + Send + Sync>;
pub type QuarantineBatchHandler =
    Arc<dyn Fn(QuarantineBatchRequest, &mut Window, &mut App) + Send + Sync>;
pub type ReleaseBatchHandler =
    Arc<dyn Fn(ReleaseBatchRequest, &mut Window, &mut App) + Send + Sync>;
pub type ItemDetailBackHandler = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;
pub type FetchItemPhotoHandler = Arc<dyn Fn(Uuid, &mut Window, &mut App) + Send + Sync>;

/// Maps [`ExpiryBand`] to an icon and Spanish label (never color alone).
#[must_use]
pub const fn expiry_band_badge(band: ExpiryBand) -> (&'static str, &'static str) {
    match band {
        ExpiryBand::Expired => ("✕", "Vencido"),
        ExpiryBand::Expiring30d => ("▲", "Vence ≤30d"),
        ExpiryBand::Expiring60d => ("◷", "Vence ≤60d"),
        ExpiryBand::Expiring90d => ("◷", "Vence ≤90d"),
        ExpiryBand::Valid => ("✓", "Vigente"),
    }
}

#[derive(Debug, Clone)]
enum PendingItemDetailSubmit {
    Transfer {
        src: Option<Uuid>,
        dst: Option<Uuid>,
        qty: String,
        reason: String,
    },
    BatchIntake {
        loc: Option<Uuid>,
        code: String,
        expires_at: String,
        qty: String,
        reason: String,
    },
    Quarantine {
        batch_id: Uuid,
        version: i64,
        reason: String,
    },
}

/// Detailed Item View (`Ficha técnica`) showing structured item specs, balances, FEFO batches,
/// modal-driven transfers/batch intake/quarantine, Multi-UOMs, RFID tags, and movement history.
pub struct ItemDetailView {
    focus_handle: FocusHandle,
    data: Option<ItemDetailData>,
    active_modal: Option<ItemDetailModal>,
    host_renders_modals: bool,
    focus_field: ItemDetailFocusField,
    transfer_src_loc: Option<Uuid>,
    transfer_dst_loc: Option<Uuid>,
    transfer_qty: String,
    transfer_reason: String,
    intake_loc: Option<Uuid>,
    intake_batch_code: String,
    intake_expires_at: String,
    intake_qty: String,
    intake_reason: String,
    quarantine_reason: String,
    transfer_src_combobox: Entity<SearchableCombobox>,
    transfer_dst_combobox: Entity<SearchableCombobox>,
    intake_loc_combobox: Entity<SearchableCombobox>,
    transfer_qty_input: Entity<TextInput>,
    transfer_reason_input: Entity<TextInput>,
    intake_batch_code_input: Entity<TextInput>,
    intake_expires_at_input: Entity<TextInput>,
    intake_qty_input: Entity<TextInput>,
    intake_reason_input: Entity<TextInput>,
    quarantine_reason_input: Entity<TextInput>,
    pending_focus: bool,
    pending_submit: Option<PendingItemDetailSubmit>,
    balances_pagination: PaginationState,
    batches_pagination: PaginationState,
    movements_pagination: PaginationState,
    page_size: usize,
    feedback: Option<SharedString>,
    on_toast: Option<ToastSink>,
    on_transfer: Option<TransferOutHandler>,
    on_batch_intake: Option<BatchIntakeHandler>,
    on_quarantine_batch: Option<QuarantineBatchHandler>,
    on_release_batch: Option<ReleaseBatchHandler>,
    on_back: Option<ItemDetailBackHandler>,
    on_fetch_photo: Option<FetchItemPhotoHandler>,
    on_page_size_change: Option<PageSizeChangeHandler>,
}

impl ItemDetailView {
    #[must_use]
    pub fn new(data: Option<ItemDetailData>, cx: &mut Context<Self>) -> Self {
        let make_input = |id: &'static str,
                          label: &'static str,
                          placeholder: &'static str,
                          initial: &'static str,
                          filter: InputFilter,
                          max_len: Option<usize>,
                          sync: fn(&mut ItemDetailView, &App),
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

        let weak_src = cx.weak_entity();
        let transfer_src_combobox = cx.new(|cx| {
            SearchableCombobox::new(
                "transfer-src-combobox",
                "Selecciona ubicación con existencias...",
                cx,
            )
            .with_label("Ubicación de origen *")
            .on_select(move |_, _, cx| {
                let weak = weak_src.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let selected = this
                            .transfer_src_combobox
                            .read(cx)
                            .selected_id()
                            .and_then(|s| Uuid::parse_str(s.as_ref()).ok());
                        if let Some(id) = selected {
                            this.set_transfer_source(id, cx);
                        }
                    });
                });
            })
        });

        let weak_dst = cx.weak_entity();
        let transfer_dst_combobox = cx.new(|cx| {
            SearchableCombobox::new(
                "transfer-dst-combobox",
                "Selecciona ubicación de destino...",
                cx,
            )
            .with_label("Ubicación de destino *")
            .on_select(move |_, _, cx| {
                let weak = weak_dst.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let selected = this
                            .transfer_dst_combobox
                            .read(cx)
                            .selected_id()
                            .and_then(|s| Uuid::parse_str(s.as_ref()).ok());
                        if let Some(id) = selected {
                            this.set_transfer_destination(id, cx);
                        }
                    });
                });
            })
        });

        let weak_intake_loc = cx.weak_entity();
        let intake_loc_combobox = cx.new(|cx| {
            SearchableCombobox::new(
                "intake-loc-combobox",
                "Selecciona ubicación de destino...",
                cx,
            )
            .with_label("Ubicación destino *")
            .on_select(move |_, _, cx| {
                let weak = weak_intake_loc.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let selected = this
                            .intake_loc_combobox
                            .read(cx)
                            .selected_id()
                            .and_then(|s| Uuid::parse_str(s.as_ref()).ok());
                        if let Some(id) = selected {
                            this.set_intake_location(id, cx);
                        }
                    });
                });
            })
        });

        let transfer_qty_input = make_input(
            "transfer-field-qty",
            "Cantidad traslado *",
            "1",
            "1",
            InputFilter::Integer,
            None,
            |v, cx| v.transfer_qty = v.transfer_qty_input.read(cx).value().to_string(),
            cx,
        );
        let transfer_reason_input = make_input(
            "transfer-field-reason",
            "Motivo (opcional)",
            "Reposición estantería",
            "",
            InputFilter::Any,
            None,
            |v, cx| v.transfer_reason = v.transfer_reason_input.read(cx).value().to_string(),
            cx,
        );
        let intake_batch_code_input = make_input(
            "intake-field-batch-code",
            "Código lote *",
            "LOT-2026-01",
            "",
            InputFilter::Any,
            None,
            |v, cx| v.intake_batch_code = v.intake_batch_code_input.read(cx).value().to_string(),
            cx,
        );
        let intake_expires_at_input = make_input(
            "intake-field-expires-at",
            "Caducidad (AAAA-MM-DD) *",
            "2027-06-30",
            "",
            InputFilter::DateIso,
            Some(10),
            |v, cx| v.intake_expires_at = v.intake_expires_at_input.read(cx).value().to_string(),
            cx,
        );
        let intake_qty_input = make_input(
            "intake-field-qty",
            "Cantidad *",
            "1",
            "1",
            InputFilter::Integer,
            None,
            |v, cx| v.intake_qty = v.intake_qty_input.read(cx).value().to_string(),
            cx,
        );
        let intake_reason_input = make_input(
            "intake-field-reason",
            "Motivo (opcional)",
            "Recepción o ajuste de inventario",
            "",
            InputFilter::Any,
            None,
            |v, cx| v.intake_reason = v.intake_reason_input.read(cx).value().to_string(),
            cx,
        );
        let quarantine_reason_input = make_input(
            "batch-quarantine-reason",
            "Motivo para cuarentena *",
            "Ej. Envase dañado o sospecha de contaminación",
            "",
            InputFilter::Any,
            None,
            |v, cx| v.quarantine_reason = v.quarantine_reason_input.read(cx).value().to_string(),
            cx,
        );

        let mut view = Self {
            focus_handle: cx.focus_handle(),
            data: None,
            active_modal: None,
            host_renders_modals: false,
            focus_field: ItemDetailFocusField::None,
            transfer_src_loc: None,
            transfer_dst_loc: None,
            transfer_qty: "1".to_string(),
            transfer_reason: String::new(),
            intake_loc: None,
            intake_batch_code: String::new(),
            intake_expires_at: String::new(),
            intake_qty: "1".to_string(),
            intake_reason: String::new(),
            quarantine_reason: String::new(),
            transfer_src_combobox,
            transfer_dst_combobox,
            intake_loc_combobox,
            transfer_qty_input,
            transfer_reason_input,
            intake_batch_code_input,
            intake_expires_at_input,
            intake_qty_input,
            intake_reason_input,
            quarantine_reason_input,
            pending_focus: false,
            pending_submit: None,
            balances_pagination: PaginationState::default(),
            batches_pagination: PaginationState::default(),
            movements_pagination: PaginationState::default(),
            page_size: PaginationState::default().page_size,
            feedback: None,
            on_toast: None,
            on_transfer: None,
            on_batch_intake: None,
            on_quarantine_batch: None,
            on_release_batch: None,
            on_back: None,
            on_fetch_photo: None,
            on_page_size_change: None,
        };
        if let Some(d) = data {
            view.set_data_internal(d, cx);
        }
        view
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

    /// Returns `true` when any item-detail modal is currently open.
    #[must_use]
    pub const fn has_active_modal(&self) -> bool {
        self.active_modal.is_some()
    }

    /// Renders the currently open modal wrapped in a full-viewport overlay container for host-level mounting.
    pub fn render_active_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let active_modal = self.active_modal?;
        let data = self.data.as_ref()?;
        let p = active_palette(cx);
        let modal_el = match active_modal {
            ItemDetailModal::Transfer => self.render_transfer_modal(p, data, cx).into_any_element(),
            ItemDetailModal::BatchIntake => {
                self.render_batch_intake_modal(p, data, cx).into_any_element()
            }
            ItemDetailModal::Quarantine { batch_id, version } => {
                self.render_quarantine_modal(p, batch_id, version, cx).into_any_element()
            }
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
    pub fn with_on_transfer(mut self, handler: TransferOutHandler) -> Self {
        self.on_transfer = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_batch_intake(mut self, handler: BatchIntakeHandler) -> Self {
        self.on_batch_intake = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_quarantine_batch(mut self, handler: QuarantineBatchHandler) -> Self {
        self.on_quarantine_batch = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_release_batch(mut self, handler: ReleaseBatchHandler) -> Self {
        self.on_release_batch = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_back(mut self, handler: ItemDetailBackHandler) -> Self {
        self.on_back = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_fetch_photo(mut self, handler: FetchItemPhotoHandler) -> Self {
        self.on_fetch_photo = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_page_size_change(mut self, handler: PageSizeChangeHandler) -> Self {
        self.on_page_size_change = Some(handler);
        self
    }

    pub fn set_page_size(&mut self, page_size: usize, cx: &mut Context<Self>) {
        let size = page_size.max(1);
        self.page_size = size;
        self.balances_pagination.set_page_size(size);
        self.batches_pagination.set_page_size(size);
        self.movements_pagination.set_page_size(size);
        cx.notify();
    }

    pub fn replace_data(&mut self, data: ItemDetailData, cx: &mut Context<Self>) {
        self.set_data_internal(data, cx);
        cx.notify();
    }

    /// Pre-populates and opens the «Ingresar lote con vencimiento» modal (reused from Conteo Rápido).
    pub fn prepare_batch_intake(
        &mut self,
        location_id: Uuid,
        suggested_qty: u32,
        cx: &mut Context<Self>,
    ) {
        self.intake_loc = Some(location_id);
        self.sync_intake_location_combobox(cx);
        let qty = suggested_qty.max(1).to_string();
        self.intake_qty = qty.clone();
        self.intake_qty_input
            .update(cx, |i, cx| i.set_value(qty, None, cx));
        self.active_modal = Some(ItemDetailModal::BatchIntake);
        self.focus_field = ItemDetailFocusField::BatchCode;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    #[must_use]
    pub const fn active_modal(&self) -> Option<ItemDetailModal> {
        self.active_modal
    }

    pub fn open_transfer_modal(&mut self, source_loc: Option<Uuid>, cx: &mut Context<Self>) {
        if let Some(ref data) = self.data
            && first_positive_source(data).is_none()
        {
            self.set_feedback(
                Some("No hay existencias disponibles para trasladar.".into()),
                cx,
            );
            return;
        }
        self.reconcile_transfer_selection(source_loc, cx);
        self.active_modal = Some(ItemDetailModal::Transfer);
        self.focus_field = ItemDetailFocusField::TransferQty;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    pub fn open_batch_intake_modal(&mut self, cx: &mut Context<Self>) {
        self.sync_intake_location_combobox(cx);
        self.active_modal = Some(ItemDetailModal::BatchIntake);
        self.focus_field = ItemDetailFocusField::BatchCode;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    pub fn open_quarantine_modal(
        &mut self,
        batch_id: Uuid,
        version: i64,
        cx: &mut Context<Self>,
    ) {
        self.quarantine_reason.clear();
        self.quarantine_reason_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.active_modal = Some(ItemDetailModal::Quarantine { batch_id, version });
        self.focus_field = ItemDetailFocusField::QuarantineReason;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    fn reset_transfer_draft(&mut self, cx: &mut Context<Self>) {
        self.transfer_qty = "1".to_string();
        self.transfer_reason.clear();
        self.transfer_qty_input
            .update(cx, |i, cx| i.set_value("1", None, cx));
        self.transfer_reason_input
            .update(cx, |i, cx| i.set_value("", None, cx));
    }

    fn reset_batch_intake_draft(&mut self, cx: &mut Context<Self>) {
        self.intake_batch_code.clear();
        self.intake_expires_at.clear();
        self.intake_qty = "1".to_string();
        self.intake_reason.clear();
        self.intake_batch_code_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.intake_expires_at_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.intake_qty_input
            .update(cx, |i, cx| i.set_value("1", None, cx));
        self.intake_reason_input
            .update(cx, |i, cx| i.set_value("", None, cx));
    }

    pub fn close_modal(&mut self, cx: &mut Context<Self>) {
        self.transfer_src_combobox.update(cx, |c, cx| c.close(cx));
        self.transfer_dst_combobox.update(cx, |c, cx| c.close(cx));
        self.intake_loc_combobox.update(cx, |c, cx| c.close(cx));
        match self.active_modal {
            Some(ItemDetailModal::Transfer) => self.reset_transfer_draft(cx),
            Some(ItemDetailModal::BatchIntake) => self.reset_batch_intake_draft(cx),
            Some(ItemDetailModal::Quarantine { .. }) => {
                self.quarantine_reason.clear();
                self.quarantine_reason_input
                    .update(cx, |i, cx| i.set_value("", None, cx));
            }
            None => {}
        }
        self.active_modal = None;
        self.focus_field = ItemDetailFocusField::None;
        self.pending_focus = true;
        self.feedback = None;
        cx.notify();
    }

    /// Clears the pending submit snapshot after the background persistence succeeded.
    pub fn confirm_submission(&mut self) {
        self.pending_submit = None;
    }

    /// Reopens the corresponding modal with typed draft intact when async persistence fails.
    pub fn restore_failed_submission(&mut self, error: SharedString, cx: &mut Context<Self>) {
        if let Some(snap) = self.pending_submit.take() {
            match snap {
                PendingItemDetailSubmit::Transfer {
                    src,
                    dst,
                    qty,
                    reason,
                } => {
                    self.transfer_src_loc = src;
                    self.transfer_dst_loc = dst;
                    self.sync_transfer_comboboxes(cx);
                    self.transfer_qty = qty.clone();
                    self.transfer_reason = reason.clone();
                    self.transfer_qty_input
                        .update(cx, |i, cx| i.set_value(qty, None, cx));
                    self.transfer_reason_input
                        .update(cx, |i, cx| i.set_value(reason, None, cx));
                    self.active_modal = Some(ItemDetailModal::Transfer);
                    self.focus_field = ItemDetailFocusField::TransferQty;
                    self.pending_focus = true;
                }
                PendingItemDetailSubmit::BatchIntake {
                    loc,
                    code,
                    expires_at,
                    qty,
                    reason,
                } => {
                    self.intake_loc = loc;
                    self.sync_intake_location_combobox(cx);
                    self.intake_batch_code = code.clone();
                    self.intake_expires_at = expires_at.clone();
                    self.intake_qty = qty.clone();
                    self.intake_reason = reason.clone();
                    self.intake_batch_code_input
                        .update(cx, |i, cx| i.set_value(code, None, cx));
                    self.intake_expires_at_input
                        .update(cx, |i, cx| i.set_value(expires_at, None, cx));
                    self.intake_qty_input
                        .update(cx, |i, cx| i.set_value(qty, None, cx));
                    self.intake_reason_input
                        .update(cx, |i, cx| i.set_value(reason, None, cx));
                    self.active_modal = Some(ItemDetailModal::BatchIntake);
                    self.focus_field = ItemDetailFocusField::BatchCode;
                    self.pending_focus = true;
                }
                PendingItemDetailSubmit::Quarantine {
                    batch_id,
                    version,
                    reason,
                } => {
                    self.quarantine_reason = reason.clone();
                    self.quarantine_reason_input
                        .update(cx, |i, cx| i.set_value(reason, None, cx));
                    self.active_modal = Some(ItemDetailModal::Quarantine { batch_id, version });
                    self.focus_field = ItemDetailFocusField::QuarantineReason;
                    self.pending_focus = true;
                }
            }
        }
        self.set_feedback(Some(error), cx);
    }

    pub fn set_cached_photo_path(
        &mut self,
        media_id: Uuid,
        local_path: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(ref mut data) = self.data
            && data.item.photo_media_id == Some(media_id)
        {
            data.photo_local_path = Some(local_path);
            cx.notify();
        }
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
    pub fn data(&self) -> Option<&ItemDetailData> {
        self.data.as_ref()
    }

    pub fn set_focus_field(&mut self, field: ItemDetailFocusField, cx: &mut Context<Self>) {
        self.focus_field = field;
        self.pending_focus = true;
        cx.notify();
    }

    #[must_use]
    pub const fn focus_field(&self) -> ItemDetailFocusField {
        self.focus_field
    }

    pub fn trigger_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handler) = self.on_back.clone() {
            handler(window, cx);
        }
    }

    pub fn set_transfer_locations(
        &mut self,
        source_location_id: Uuid,
        target_location_id: Uuid,
        cx: &mut Context<Self>,
    ) {
        self.transfer_src_loc = Some(source_location_id);
        self.transfer_dst_loc = Some(target_location_id);
        self.sync_transfer_comboboxes(cx);
        cx.notify();
    }

    pub fn set_transfer_source(&mut self, source_location_id: Uuid, cx: &mut Context<Self>) {
        let Some(ref data) = self.data else {
            return;
        };
        let available = available_qty_at(data, source_location_id);
        if available == 0 {
            self.set_feedback(
                Some(
                    "Selecciona una ubicación de origen con existencias disponibles (> 0)."
                        .into(),
                ),
                cx,
            );
            self.sync_transfer_comboboxes(cx);
            return;
        }
        self.transfer_src_loc = Some(source_location_id);
        if self.transfer_dst_loc == Some(source_location_id) {
            self.transfer_dst_loc = data
                .all_locations
                .iter()
                .map(|(id, _)| *id)
                .find(|id| *id != source_location_id);
        }
        self.feedback = None;
        self.sync_transfer_comboboxes(cx);
        cx.notify();
    }

    pub fn set_transfer_destination(&mut self, target_location_id: Uuid, cx: &mut Context<Self>) {
        if self.transfer_src_loc == Some(target_location_id) {
            self.set_feedback(
                Some("Origen y destino deben ser ubicaciones distintas.".into()),
                cx,
            );
            self.sync_transfer_comboboxes(cx);
            return;
        }
        self.transfer_dst_loc = Some(target_location_id);
        self.feedback = None;
        self.sync_transfer_comboboxes(cx);
        cx.notify();
    }

    #[must_use]
    pub const fn transfer_locations(&self) -> (Option<Uuid>, Option<Uuid>) {
        (self.transfer_src_loc, self.transfer_dst_loc)
    }

    #[must_use]
    pub fn transfer_reason(&self) -> &str {
        &self.transfer_reason
    }

    pub fn set_intake_location(&mut self, location_id: Uuid, cx: &mut Context<Self>) {
        self.intake_loc = Some(location_id);
        self.sync_intake_location_combobox(cx);
        cx.notify();
    }

    pub fn submit_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(src) = self.transfer_src_loc else {
            if let Some(d) = self.data.as_ref()
                && !d.permissions.can_use()
            {
                self.set_feedback(
                    Some("Sin permiso 'inventory_use' para registrar traslados.".into()),
                    cx,
                );
                return false;
            }
            if self.data.is_some() {
                self.set_feedback(Some("Selecciona una ubicación de origen.".into()), cx);
            }
            return false;
        };
        let Some((item_id, can_use, base_unit, available, src_name)) =
            self.data.as_ref().map(|d| {
                let avail = available_qty_at(d, src);
                let name = d
                    .all_locations
                    .iter()
                    .find(|(id, _)| *id == src)
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| "la ubicación seleccionada".to_string());
                (
                    d.item.id,
                    d.permissions.can_use(),
                    d.item.base_unit,
                    avail,
                    name,
                )
            })
        else {
            return false;
        };
        if !can_use {
            self.set_feedback(
                Some("Sin permiso 'inventory_use' para registrar traslados.".into()),
                cx,
            );
            return false;
        }
        let Some(dst) = self.transfer_dst_loc else {
            self.set_feedback(Some("Selecciona una ubicación de destino.".into()), cx);
            return false;
        };
        if src == dst {
            self.set_feedback(
                Some("Origen y destino deben ser ubicaciones distintas.".into()),
                cx,
            );
            return false;
        }
        let qty_raw = self.transfer_qty_input.read(cx).value().to_string();
        let reason_raw = self.transfer_reason_input.read(cx).value().to_string();
        self.transfer_qty = qty_raw.clone();
        self.transfer_reason = reason_raw.clone();
        let Ok(qty) = qty_raw.trim().parse::<u32>() else {
            self.set_feedback(
                Some("Cantidad a trasladar debe ser un entero positivo.".into()),
                cx,
            );
            return false;
        };
        if qty == 0 {
            self.set_feedback(
                Some("Cantidad a trasladar debe ser mayor que 0.".into()),
                cx,
            );
            return false;
        }
        if available == 0 {
            self.set_feedback(
                Some(
                    format!("No hay existencias disponibles en «{src_name}» para trasladar.")
                        .into(),
                ),
                cx,
            );
            return false;
        }
        if qty > available {
            let unit = unit_label_es(base_unit, available);
            self.set_feedback(
                Some(
                    format!(
                        "No puedes trasladar {qty} {unit}: solo hay {available} disponibles en «{src_name}»."
                    )
                    .into(),
                ),
                cx,
            );
            return false;
        }

        let req = TransferOutRequest {
            item_id,
            source_location_id: src,
            target_location_id: dst,
            qty,
            reason: non_empty(&reason_raw),
        };
        self.pending_submit = Some(PendingItemDetailSubmit::Transfer {
            src: self.transfer_src_loc,
            dst: self.transfer_dst_loc,
            qty: qty_raw,
            reason: reason_raw,
        });
        self.feedback = None;
        self.reset_transfer_draft(cx);
        self.active_modal = None;
        self.focus_field = ItemDetailFocusField::None;
        self.pending_focus = true;
        cx.notify();

        if let Some(handler) = self.on_transfer.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn submit_batch_intake(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((item_id, can_use, item_kind)) = self
            .data
            .as_ref()
            .map(|d| (d.item.id, d.permissions.can_use(), d.item.item_kind))
        else {
            return false;
        };
        if !can_use {
            self.set_feedback(
                Some("Sin permiso 'inventory_use' para ingresar lotes.".into()),
                cx,
            );
            return false;
        }
        if item_kind != ItemKind::ExpirableConsumable {
            self.set_feedback(
                Some("El ingreso con lote aplica únicamente a consumibles caducables.".into()),
                cx,
            );
            return false;
        }
        let Some(location_id) = self.intake_loc else {
            self.set_feedback(
                Some("Selecciona la ubicación de destino del lote.".into()),
                cx,
            );
            return false;
        };
        let code_raw = self.intake_batch_code_input.read(cx).value().to_string();
        let exp_raw = self.intake_expires_at_input.read(cx).value().to_string();
        let qty_raw = self.intake_qty_input.read(cx).value().to_string();
        let reason_raw = self.intake_reason_input.read(cx).value().to_string();
        self.intake_batch_code = code_raw.clone();
        self.intake_expires_at = exp_raw.clone();
        self.intake_qty = qty_raw.clone();
        self.intake_reason = reason_raw.clone();
        let batch_code = code_raw.trim().to_string();
        let expires_at = exp_raw.trim().to_string();
        if batch_code.is_empty() || !is_valid_iso_calendar_date(&expires_at) {
            self.set_feedback(
                Some(
                    "Ingresa código de lote no vacío y fecha de caducidad válida (AAAA-MM-DD)."
                        .into(),
                ),
                cx,
            );
            return false;
        }
        let Ok(qty) = qty_raw.trim().parse::<u32>() else {
            self.set_feedback(
                Some("La cantidad del lote debe ser un entero positivo.".into()),
                cx,
            );
            return false;
        };
        if qty == 0 {
            self.set_feedback(
                Some("La cantidad del lote debe ser mayor que 0.".into()),
                cx,
            );
            return false;
        }

        let req = BatchIntakeRequest {
            item_id,
            location_id,
            qty,
            batch_code,
            expires_at,
            reason: non_empty(&reason_raw),
        };
        self.pending_submit = Some(PendingItemDetailSubmit::BatchIntake {
            loc: self.intake_loc,
            code: code_raw,
            expires_at: exp_raw,
            qty: qty_raw,
            reason: reason_raw,
        });
        self.feedback = None;
        self.reset_batch_intake_draft(cx);
        self.active_modal = None;
        self.focus_field = ItemDetailFocusField::None;
        self.pending_focus = true;
        cx.notify();

        if let Some(handler) = self.on_batch_intake.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn trigger_quarantine(
        &mut self,
        batch_id: Uuid,
        expected_version: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((item_id, can_manage)) = self
            .data
            .as_ref()
            .map(|d| (d.item.id, d.permissions.can_manage()))
        else {
            return false;
        };
        if !can_manage {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para poner lotes en cuarentena.".into()),
                cx,
            );
            return false;
        }
        let reason_raw = self.quarantine_reason_input.read(cx).value().to_string();
        self.quarantine_reason = reason_raw.clone();
        let reason = reason_raw.trim().to_string();
        if reason.is_empty() {
            self.set_feedback(
                Some("El motivo de cuarentena es obligatorio antes de confirmar.".into()),
                cx,
            );
            return false;
        }
        let req = QuarantineBatchRequest {
            item_id,
            batch_id,
            expected_version,
            reason,
        };
        self.pending_submit = Some(PendingItemDetailSubmit::Quarantine {
            batch_id,
            version: expected_version,
            reason: reason_raw,
        });
        self.feedback = None;
        self.quarantine_reason.clear();
        self.quarantine_reason_input
            .update(cx, |i, cx| i.set_value("", None, cx));
        self.active_modal = None;
        self.focus_field = ItemDetailFocusField::None;
        self.pending_focus = true;
        cx.notify();

        if let Some(handler) = self.on_quarantine_batch.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn trigger_release(
        &mut self,
        batch_id: Uuid,
        expected_version: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ref data) = self.data else {
            return false;
        };
        if !data.permissions.can_manage() {
            self.set_feedback(
                Some("Sin permiso 'inventory_manage' para liberar lotes de cuarentena.".into()),
                cx,
            );
            return false;
        }
        let req = ReleaseBatchRequest {
            item_id: data.item.id,
            batch_id,
            expected_version,
        };
        self.feedback = None;
        cx.notify();
        if let Some(handler) = self.on_release_batch.clone() {
            handler(req, window, cx);
        }
        true
    }

    fn set_data_internal(&mut self, data: ItemDetailData, cx: &mut Context<Self>) {
        let item_changed = self.data.as_ref().map(|d| d.item.id) != Some(data.item.id);
        if item_changed {
            self.active_modal = None;
            self.focus_field = ItemDetailFocusField::None;
            self.pending_focus = false;
            self.feedback = None;
            self.pending_submit = None;
            self.reset_transfer_draft(cx);
            self.reset_batch_intake_draft(cx);
            self.quarantine_reason.clear();
            self.quarantine_reason_input
                .update(cx, |i, cx| i.set_value("", None, cx));
            self.transfer_src_loc = None;
            self.transfer_dst_loc = None;
            self.intake_loc = None;
            self.balances_pagination.page = 1;
            self.batches_pagination.page = 1;
            self.movements_pagination.page = 1;
        }
        if self
            .intake_loc
            .is_none_or(|id| !data.all_locations.iter().any(|(lid, _)| *lid == id))
        {
            self.intake_loc = data
                .item
                .default_location_id
                .or_else(|| data.all_locations.first().map(|(id, _)| *id));
        }
        self.data = Some(data);
        self.reconcile_transfer_selection(None, cx);
        self.sync_intake_location_combobox(cx);
    }

    fn sync_intake_location_combobox(&mut self, cx: &mut Context<Self>) {
        let Some(ref data) = self.data else {
            return;
        };
        let options: Vec<ComboboxOption> = data
            .all_locations
            .iter()
            .map(|(loc_id, loc_name)| ComboboxOption::new(loc_id.to_string(), loc_name.clone()))
            .collect();
        let selected = self
            .intake_loc
            .map(|id| SharedString::from(id.to_string()));
        self.intake_loc_combobox.update(cx, |cb, cx| {
            cb.set_options(options, cx);
            cb.set_selected(selected, cx);
        });
    }

    fn reconcile_transfer_selection(
        &mut self,
        preferred_src: Option<Uuid>,
        cx: &mut Context<Self>,
    ) {
        let Some(ref data) = self.data else {
            return;
        };
        let next_src = preferred_src
            .filter(|id| available_qty_at(data, *id) > 0)
            .or_else(|| self.transfer_src_loc.filter(|id| available_qty_at(data, *id) > 0))
            .or_else(|| first_positive_source(data));
        let next_dst = self
            .transfer_dst_loc
            .filter(|id| Some(*id) != next_src && data.all_locations.iter().any(|(lid, _)| lid == id))
            .or_else(|| {
                data.all_locations
                    .iter()
                    .map(|(id, _)| *id)
                    .find(|id| Some(*id) != next_src)
            });
        self.transfer_src_loc = next_src;
        self.transfer_dst_loc = next_dst;
        self.sync_transfer_comboboxes(cx);
    }

    fn sync_transfer_comboboxes(&mut self, cx: &mut Context<Self>) {
        let Some(ref data) = self.data else {
            return;
        };
        let qty_by_loc: HashMap<Uuid, u32> = data
            .balances
            .iter()
            .map(|b| (b.location_id, b.folded_qty))
            .collect();
        let src_options: Vec<ComboboxOption> = data
            .all_locations
            .iter()
            .filter_map(|(loc_id, loc_name)| {
                let qty = qty_by_loc.get(loc_id).copied().unwrap_or(0);
                if qty == 0 {
                    return None;
                }
                let unit = unit_label_es(data.item.base_unit, qty);
                Some(
                    ComboboxOption::new(loc_id.to_string(), loc_name.clone())
                        .with_subtitle(format!("Disponibles: {qty} {unit}")),
                )
            })
            .collect();
        let dst_options: Vec<ComboboxOption> = data
            .all_locations
            .iter()
            .filter(|(loc_id, _)| Some(*loc_id) != self.transfer_src_loc)
            .map(|(loc_id, loc_name)| {
                let qty = qty_by_loc.get(loc_id).copied().unwrap_or(0);
                let unit = unit_label_es(data.item.base_unit, qty);
                ComboboxOption::new(loc_id.to_string(), loc_name.clone())
                    .with_subtitle(format!("Actual: {qty} {unit}"))
            })
            .collect();

        let src_selected = self
            .transfer_src_loc
            .map(|id| SharedString::from(id.to_string()));
        let dst_selected = self
            .transfer_dst_loc
            .map(|id| SharedString::from(id.to_string()));

        self.transfer_src_combobox.update(cx, |cb, cx| {
            cb.set_options(src_options, cx);
            cb.set_selected(src_selected, cx);
        });
        self.transfer_dst_combobox.update(cx, |cb, cx| {
            cb.set_options(dst_options, cx);
            cb.set_selected(dst_selected, cx);
        });
    }

    fn focus_handle_for_field(&self, field: ItemDetailFocusField, cx: &App) -> FocusHandle {
        match field {
            ItemDetailFocusField::TransferQty => self.transfer_qty_input.focus_handle(cx),
            ItemDetailFocusField::TransferReason => self.transfer_reason_input.focus_handle(cx),
            ItemDetailFocusField::BatchCode => self.intake_batch_code_input.focus_handle(cx),
            ItemDetailFocusField::BatchExpiresAt => self.intake_expires_at_input.focus_handle(cx),
            ItemDetailFocusField::BatchQty => self.intake_qty_input.focus_handle(cx),
            ItemDetailFocusField::BatchReason => self.intake_reason_input.focus_handle(cx),
            ItemDetailFocusField::QuarantineReason => self.quarantine_reason_input.focus_handle(cx),
            ItemDetailFocusField::None => self.focus_handle.clone(),
        }
    }

    fn focused_field_from_window(&self, window: &Window, cx: &App) -> ItemDetailFocusField {
        if self.transfer_qty_input.read(cx).is_focused(window) {
            ItemDetailFocusField::TransferQty
        } else if self.transfer_reason_input.read(cx).is_focused(window) {
            ItemDetailFocusField::TransferReason
        } else if self.intake_batch_code_input.read(cx).is_focused(window) {
            ItemDetailFocusField::BatchCode
        } else if self.intake_expires_at_input.read(cx).is_focused(window) {
            ItemDetailFocusField::BatchExpiresAt
        } else if self.intake_qty_input.read(cx).is_focused(window) {
            ItemDetailFocusField::BatchQty
        } else if self.intake_reason_input.read(cx).is_focused(window) {
            ItemDetailFocusField::BatchReason
        } else if self.quarantine_reason_input.read(cx).is_focused(window) {
            ItemDetailFocusField::QuarantineReason
        } else {
            self.focus_field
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
            } else {
                self.focus_field = ItemDetailFocusField::None;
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
            let current = self.focused_field_from_window(window, cx);
            self.focus_field = match modal {
                ItemDetailModal::Transfer => match current {
                    ItemDetailFocusField::TransferQty => ItemDetailFocusField::TransferReason,
                    ItemDetailFocusField::TransferReason => ItemDetailFocusField::TransferQty,
                    _ => ItemDetailFocusField::TransferQty,
                },
                ItemDetailModal::BatchIntake => {
                    let order = [
                        ItemDetailFocusField::BatchCode,
                        ItemDetailFocusField::BatchExpiresAt,
                        ItemDetailFocusField::BatchQty,
                        ItemDetailFocusField::BatchReason,
                    ];
                    let pos = order.iter().position(|f| *f == current);
                    match pos {
                        Some(i) => {
                            let next = if rev {
                                (i + order.len() - 1) % order.len()
                            } else {
                                (i + 1) % order.len()
                            };
                            order[next]
                        }
                        None => order[0],
                    }
                }
                ItemDetailModal::Quarantine { .. } => ItemDetailFocusField::QuarantineReason,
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
            match modal {
                ItemDetailModal::Transfer => {
                    self.submit_transfer(window, cx);
                }
                ItemDetailModal::BatchIntake => {
                    let current = self.focused_field_from_window(window, cx);
                    match current {
                        ItemDetailFocusField::BatchCode
                            if self.intake_expires_at_input.read(cx).value().trim().is_empty() =>
                        {
                            self.focus_field = ItemDetailFocusField::BatchExpiresAt;
                            let fh = self.focus_handle_for_field(self.focus_field, cx);
                            window.focus(&fh, cx);
                        }
                        ItemDetailFocusField::BatchExpiresAt => {
                            if self.intake_batch_code_input.read(cx).value().trim().is_empty() {
                                self.focus_field = ItemDetailFocusField::BatchCode;
                                let fh = self.focus_handle_for_field(self.focus_field, cx);
                                window.focus(&fh, cx);
                            } else if self.intake_qty_input.read(cx).value().trim().is_empty() {
                                self.focus_field = ItemDetailFocusField::BatchQty;
                                let fh = self.focus_handle_for_field(self.focus_field, cx);
                                window.focus(&fh, cx);
                            } else {
                                self.submit_batch_intake(window, cx);
                            }
                        }
                        _ => {
                            self.submit_batch_intake(window, cx);
                        }
                    }
                }
                ItemDetailModal::Quarantine { batch_id, version } => {
                    self.trigger_quarantine(batch_id, version, window, cx);
                }
            }
            cx.stop_propagation();
        }
    }

    fn render_overview_panel(
        &self,
        p: WarehousePalette,
        data: &ItemDetailData,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (kind_tone, kind_icon, kind_label) = match data.item.item_kind {
            ItemKind::Consumable => (StatusTone::Neutral, IconName::Cube, "Consumible"),
            ItemKind::ExpirableConsumable => (StatusTone::Warning, IconName::Clock, "Caducable (FEFO)"),
            ItemKind::ReusableAsset => (StatusTone::Accent, IconName::Wrench, "Activo reutilizable"),
        };

        let photo_id = data.item.photo_media_id;
        let local_photo_path = data
            .photo_local_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from);
        let needs_photo_download = photo_id.is_some() && local_photo_path.is_none();
        let photo_status = match (data.item.photo_media_id, local_photo_path.is_some()) {
            (Some(_), true) => "Foto en caché local",
            (Some(_), false) => "Foto en servidor",
            (None, _) => "Sin fotografía",
        };
        let unit_display = match data.pack_size_note.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(note) => format!("{} · {note}", unit_label_es(data.item.base_unit, 2)),
            None => unit_label_es(data.item.base_unit, 2).to_string(),
        };
        let default_loc_display = data
            .default_location_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Sin asignar");
        let supplier_display = data
            .preferred_supplier_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Sin asignar");

        let mut specs_grid = div()
            .flex_1()
            .min_w(px(300.0))
            .flex()
            .flex_wrap()
            .gap_2p5()
            .child(spec_cell(
                p,
                "TIPO",
                render_status_badge(p, kind_tone, kind_icon, kind_label).into_any_element(),
            ))
            .child(spec_cell(
                p,
                "SKU",
                match data.item.sku.as_deref().filter(|s| !s.trim().is_empty()) {
                    Some(sku) => render_copyable_text(
                        p,
                        "detail-sku",
                        sku.to_string(),
                        cx.listener(|this, val: &str, _, cx| {
                            this.set_feedback(Some(format!("SKU copiado: {val}").into()), cx);
                        }),
                    )
                    .into_any_element(),
                    None => render_tech_tag(p, "Sin SKU").into_any_element(),
                },
            ))
            .child(spec_cell(
                p,
                "CÓDIGO DE BARRAS",
                match data.item.barcode.as_deref().filter(|s| !s.trim().is_empty()) {
                    Some(barcode) => render_copyable_text(
                        p,
                        "detail-barcode",
                        barcode.to_string(),
                        cx.listener(|this, val: &str, _, cx| {
                            this.set_feedback(
                                Some(format!("Código de barras copiado: {val}").into()),
                                cx,
                            );
                        }),
                    )
                    .into_any_element(),
                    None => spec_text(p, "—").into_any_element(),
                },
            ))
            .child(spec_cell(
                p,
                "CATEGORÍA",
                spec_text(p, &data.item.category).into_any_element(),
            ))
            .child(spec_cell(
                p,
                "UNIDAD BASE",
                spec_text(p, &unit_display).into_any_element(),
            ))
            .child(spec_cell(
                p,
                "UBICACIÓN PREDETERMINADA",
                spec_text(p, default_loc_display).into_any_element(),
            ))
            .child(spec_cell(
                p,
                "PROVEEDOR PREFERIDO",
                spec_text(p, supplier_display).into_any_element(),
            ));

        if data.item.item_kind == ItemKind::ReusableAsset {
            if let Some(status) = data.item.asset_status {
                specs_grid = specs_grid.child(spec_cell(
                    p,
                    "ESTADO ACTIVO",
                    render_tech_tag(p, asset_status_label(status)).into_any_element(),
                ));
            }
            if let Some(date) = data.item.next_maintenance_date.as_deref() {
                specs_grid = specs_grid.child(spec_cell(
                    p,
                    "PRÓX. MANTENIMIENTO",
                    spec_text(p, date).into_any_element(),
                ));
            }
            if let Some(notes) = data
                .item
                .maintenance_notes
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                specs_grid = specs_grid.child(spec_cell(
                    p,
                    "NOTAS MANTENIMIENTO",
                    render_copyable_text(
                        p,
                        "detail-maintenance-notes",
                        notes.to_string(),
                        cx.listener(|this, _, _, cx| {
                            this.set_feedback(
                                Some("Notas de mantenimiento copiadas.".into()),
                                cx,
                            );
                        }),
                    )
                    .into_any_element(),
                ));
            }
        }

        let photo_box = div()
            .w(px(176.0))
            .flex_shrink_0()
            .p_2()
            .rounded_sm()
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.elevated_bg)
            .flex()
            .flex_col()
            .items_center()
            .justify_between()
            .gap_2()
            .child(if let Some(path) = local_photo_path {
                div()
                    .w(px(160.0))
                    .h(px(160.0))
                    .rounded_sm()
                    .overflow_hidden()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.app_bg)
                    .child(
                        img(path)
                            .id("detail-item-photo-img")
                            .debug_selector(|| "detail-item-photo-img".to_string())
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .with_fallback(move || {
                                div()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::Camera, 28.0, p.text_muted))
                                    .into_any_element()
                            }),
                    )
                    .into_any_element()
            } else {
                div()
                    .w(px(160.0))
                    .h(px(128.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.app_bg)
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(icon(IconName::Camera, 28.0, p.text_muted))
                    .child(
                        div()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(16.0))
                            .text_color(p.text_muted)
                            .child(photo_status),
                    )
                    .into_any_element()
            })
            .when(data.photo_local_path.as_deref().is_some_and(|s| !s.trim().is_empty()), |el| {
                el.child(
                    div()
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(16.0))
                        .text_color(p.text_muted)
                        .child(photo_status),
                )
            })
            .when(needs_photo_download, |el| {
                let mid = photo_id.expect("checked Some");
                el.child(render_button(
                    p,
                    "btn-fetch-item-photo",
                    None,
                    "Descargar foto",
                    Some(IconName::Camera),
                    ButtonVariant::Secondary,
                    ButtonSize::Sm,
                    false,
                    cx.listener(move |this, _, window, cx| {
                        if let Some(handler) = this.on_fetch_photo.clone() {
                            handler(mid, window, cx);
                        }
                    }),
                ))
            });

        let item_notes = data
            .item_notes
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string);

        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_stretch()
                    .gap_4()
                    .child(photo_box)
                    .child(specs_grid),
            )
            .when_some(item_notes, |col, notes| {
                col.child(
                    div()
                        .w_full()
                        .p_2p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.elevated_bg)
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(16.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_muted)
                                .child("NOTAS DEL ARTÍCULO"),
                        )
                        .child(render_copyable_text(
                            p,
                            "detail-item-notes",
                            notes,
                            cx.listener(|this, _, _, cx| {
                                this.set_feedback(
                                    Some("Notas del artículo copiadas.".into()),
                                    cx,
                                );
                            }),
                        )),
                )
            })
            .when(!data.item.uoms.is_empty(), |col| {
                let mut row = div().w_full().flex().flex_wrap().items_center().gap_2().child(
                    div()
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(16.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_muted)
                        .child("Presentaciones (Multi-UOM):"),
                );
                for uom in &data.item.uoms {
                    let base_lbl = unit_label_es(data.item.base_unit, uom.factor_to_base);
                    row = row.child(render_tech_tag(
                        p,
                        format!(
                            "{} ({}) = {} {base_lbl}",
                            uom.uom_label, uom.uom_code, uom.factor_to_base
                        ),
                    ));
                }
                col.child(row)
            })
            .when(!data.rfid_tags.is_empty(), |col| {
                let mut row = div().w_full().flex().flex_wrap().items_center().gap_2().child(
                    div()
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(16.0))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.text_muted)
                        .child("Etiquetas RFID:"),
                );
                for (idx, tag) in data.rfid_tags.iter().enumerate() {
                    row = row.child(render_copyable_text(
                        p,
                        ElementId::Name(format!("detail-rfid-{idx}").into()),
                        tag.epc.clone(),
                        cx.listener(|this, val: &str, _, cx| {
                            this.set_feedback(Some(format!("EPC copiado: {val}").into()), cx);
                        }),
                    ));
                }
                col.child(row)
            })
            .into_any_element();

        render_section_panel(
            p,
            "detail-overview-section",
            None,
            "Resumen técnico",
            Some("Propiedades, ubicación predeterminada, proveedor, unidades y referencia visual.".into()),
            None,
            body,
        )
    }

    fn render_transfer_modal(
        &self,
        p: WarehousePalette,
        data: &ItemDetailData,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let available = self
            .transfer_src_loc
            .map_or(0, |src| available_qty_at(data, src));
        let unit = unit_label_es(data.item.base_unit, available);
        let can_submit = self.transfer_src_loc.is_some()
            && self.transfer_dst_loc.is_some()
            && self.transfer_src_loc != self.transfer_dst_loc
            && available > 0;

        let availability_badge = if available > 0 {
            render_status_badge(
                p,
                StatusTone::Ok,
                IconName::CheckCircle,
                format!("Disponibles en origen: {available} {unit}"),
            )
            .into_any_element()
        } else {
            render_status_badge(
                p,
                StatusTone::Warning,
                IconName::Warning,
                "Sin existencias disponibles en origen",
            )
            .into_any_element()
        };

        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_end()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(self.transfer_src_combobox.clone()),
                    )
                    .child(
                        div()
                            .h(px(36.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .px_1()
                            .child(icon(IconName::ArrowRight, 16.0, p.text_muted)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(self.transfer_dst_combobox.clone()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .font_features(tabular_nums())
                    .child(availability_badge),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(div().w(px(160.0)).child(self.transfer_qty_input.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(self.transfer_reason_input.clone()),
                    ),
            )
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "btn-cancel-transfer-modal",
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
                "btn-submit-transfer",
                Some("btn-submit-transfer".to_string()),
                "Confirmar traslado",
                Some(IconName::ArrowsLeftRight),
                ButtonVariant::Primary,
                ButtonSize::Md,
                !can_submit,
                cx.listener(|this, _, window, cx| {
                    this.submit_transfer(window, cx);
                }),
            ))
            .into_any_element();

        render_modal(
            p,
            "item-transfer-modal",
            Some("item-transfer-modal".to_string()),
            "Trasladar existencias",
            Some(format!("Mover unidades de «{}» entre ubicaciones.", data.item.name).into()),
            620.0,
            body,
            footer,
            cx.listener(|this, _, _, cx| {
                this.close_modal(cx);
            }),
        )
    }

    fn render_batch_intake_modal(
        &self,
        p: WarehousePalette,
        _data: &ItemDetailData,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(self.intake_loc_combobox.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .child(self.intake_batch_code_input.clone()),
                    )
                    .child(
                        div()
                            .w(px(210.0))
                            .child(self.intake_expires_at_input.clone()),
                    )
                    .child(div().w(px(130.0)).child(self.intake_qty_input.clone())),
            )
            .child(self.intake_reason_input.clone())
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "btn-cancel-batch-modal",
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
                "btn-submit-batch-intake",
                Some("btn-submit-batch-intake".to_string()),
                "Ingresar lote",
                Some(IconName::Plus),
                ButtonVariant::Primary,
                ButtonSize::Md,
                false,
                cx.listener(|this, _, window, cx| {
                    this.submit_batch_intake(window, cx);
                }),
            ))
            .into_any_element();

        render_modal(
            p,
            "item-batch-modal",
            Some("item-batch-modal".to_string()),
            "Ingresar lote con vencimiento",
            Some("Registra lote y fecha de caducidad para orden FEFO automático.".into()),
            620.0,
            body,
            footer,
            cx.listener(|this, _, _, cx| {
                this.close_modal(cx);
            }),
        )
    }

    fn render_quarantine_modal(
        &self,
        p: WarehousePalette,
        batch_id: Uuid,
        version: i64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let body = div()
            .flex()
            .flex_col()
            .gap_3()
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(self.quarantine_reason_input.clone())
            .into_any_element();

        let footer = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "btn-cancel-quarantine-modal",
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
                "btn-confirm-quarantine-modal",
                None,
                "Confirmar cuarentena",
                Some(IconName::Warning),
                ButtonVariant::Danger,
                ButtonSize::Md,
                false,
                cx.listener(move |this, _, window, cx| {
                    this.trigger_quarantine(batch_id, version, window, cx);
                }),
            ))
            .into_any_element();

        render_modal(
            p,
            "item-quarantine-modal",
            Some("item-quarantine-modal".to_string()),
            "Poner lote en cuarentena",
            Some("El lote quedará bloqueado para salidas hasta que sea liberado.".into()),
            520.0,
            body,
            footer,
            cx.listener(|this, _, _, cx| {
                this.close_modal(cx);
            }),
        )
    }
}

impl Focusable for ItemDetailView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ItemDetailView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_focus {
            self.pending_focus = false;
            let fh = if self.active_modal.is_some() {
                self.focus_handle_for_field(self.focus_field, cx)
            } else {
                self.focus_handle.clone()
            };
            window.focus(&fh, cx);
        }
        let p = active_palette(cx);
        let Some(data) = self.data.as_ref() else {
            return div()
                .id("item-detail-empty")
                .size_full()
                .p_5()
                .bg(p.app_bg)
                .font_family(FONT_UI)
                .flex()
                .items_center()
                .justify_center()
                .child(render_empty_state(
                    p,
                    IconName::Package,
                    "Sin artículo seleccionado",
                    Some("Selecciona un artículo en el tablero o catálogo para abrir su ficha técnica.".into()),
                ));
        };

        let unit = unit_label_es(data.item.base_unit, data.total_folded_qty);
        let is_expirable = data.item.item_kind == ItemKind::ExpirableConsumable;
        let can_use = data.permissions.can_use();
        let can_manage = data.permissions.can_manage();
        let has_positive_stock = data.balances.iter().any(|b| b.folded_qty > 0);

        let kpi_strip = div()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(render_kpi_tile(
                p,
                "detail-kpi-total",
                None,
                "EXISTENCIA TOTAL",
                format!("{} {unit}", data.total_folded_qty),
                Some(format!("{} ubicación(es)", data.balances.len()).into()),
                IconName::Package,
                StatusTone::Neutral,
                false,
                None,
            ))
            .child(render_kpi_tile(
                p,
                "detail-kpi-min",
                None,
                "MÍNIMO / PAR",
                format!("{} / {}", data.item.min_stock, data.item.par_level),
                Some(data.item.category.clone().into()),
                IconName::SlidersHorizontal,
                StatusTone::Neutral,
                false,
                None,
            ))
            .child(render_kpi_tile(
                p,
                "detail-kpi-movements",
                None,
                "MOVIMIENTOS · RFID",
                format!("{} · {}", data.movements.len(), data.rfid_tags.len()),
                Some(
                    if is_expirable {
                        format!("{} lotes registrados", data.batches.len())
                    } else if data.rfid_tags.is_empty() {
                        "Historial de movimientos".to_string()
                    } else {
                        format!("{} etiqueta(s) RFID", data.rfid_tags.len())
                    }
                    .into(),
                ),
                IconName::Broadcast,
                StatusTone::Neutral,
                false,
                None,
            ));

        let balance_cols = [
            TableColumn::flex("UBICACIÓN", 200.0, TableAlign::Left),
            TableColumn::fixed("EXISTENCIA", 140.0, TableAlign::Right),
            TableColumn::fixed("ACCIONES", 140.0, TableAlign::Right),
        ];
        let mut balances_table = div()
            .id("detail-balances-table")
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &balance_cols));
        let total_balances = data.balances.len();
        if data.balances.is_empty() {
            balances_table = balances_table.child(render_empty_state(
                p,
                IconName::MapPin,
                "Sin saldos por ubicación",
                None,
            ));
        } else {
            let range = self.balances_pagination.slice_range(total_balances);
            let slice_end = range.end;
            let can_transfer = can_use && data.all_locations.len() >= 2;
            for idx in range {
                let bal = &data.balances[idx];
                let src_loc = bal.location_id;
                let row_unit = unit_label_es(data.item.base_unit, bal.folded_qty);
                balances_table = balances_table.child(
                    div()
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < slice_end, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .font_features(tabular_nums())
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
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(bal.location_name.clone()),
                        )
                        .child(
                            div()
                                .w(px(140.0))
                                .flex_shrink_0()
                                .font_family(FONT_DISPLAY)
                                .text_size(px(TYPE_SUBHEADING))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(p.text_primary)
                                .text_right()
                                .child(format!("{} {row_unit}", bal.folded_qty)),
                        )
                        .child(
                            div()
                                .w(px(140.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .when(can_transfer, |el| {
                                    let row_disabled = bal.folded_qty == 0;
                                    el.child(render_button(
                                        p,
                                        ElementId::Name(format!("btn-row-transfer-{src_loc}").into()),
                                        Some(format!("btn-row-transfer-{src_loc}")),
                                        "Trasladar",
                                        Some(IconName::ArrowsLeftRight),
                                        ButtonVariant::Secondary,
                                        ButtonSize::Sm,
                                        row_disabled,
                                        cx.listener(move |this, _, window, cx| {
                                            this.open_transfer_modal(Some(src_loc), cx);
                                            this.focus_handle.focus(window, cx);
                                        }),
                                    ))
                                }),
                        ),
                );
            }
        }

        let batch_cols = [
            TableColumn::fixed("LOTE", 120.0, TableAlign::Left),
            TableColumn::flex("UBICACIÓN", 136.0, TableAlign::Left),
            TableColumn::fixed("CADUCIDAD", 132.0, TableAlign::Left),
            TableColumn::fixed("ESTADO", 136.0, TableAlign::Left),
            TableColumn::fixed("CANTIDAD", 104.0, TableAlign::Right),
            TableColumn::fixed("ACCIÓN", 124.0, TableAlign::Right),
        ];
        let mut batches_table = div()
            .id("detail-batches-table")
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &batch_cols));
        let total_batches = data.batches.len();
        if data.batches.is_empty() {
            batches_table = batches_table.child(render_empty_state(
                p,
                IconName::Clock,
                "Sin lotes registrados",
                Some("Pulsa «Ingresar lote» arriba para dar de alta un lote con vencimiento.".into()),
            ));
        } else {
            let range = self.batches_pagination.slice_range(total_batches);
            let slice_end = range.end;
            for idx in range {
                let b = &data.batches[idx];
                let (_icon, band_label) = expiry_band_badge(b.expiry_band);
                let (band_tone, band_icon) = match b.expiry_band {
                    ExpiryBand::Expired => (StatusTone::Critical, IconName::XCircle),
                    ExpiryBand::Expiring30d => (StatusTone::Warning, IconName::Warning),
                    ExpiryBand::Expiring60d | ExpiryBand::Expiring90d => {
                        (StatusTone::Warning, IconName::Clock)
                    }
                    ExpiryBand::Valid => (StatusTone::Ok, IconName::CheckCircle),
                };
                let status_txt = match b.status {
                    BatchStatus::Active => "Activo",
                    BatchStatus::Quarantined => "En cuarentena",
                    BatchStatus::Depleted => "Agotado",
                };
                let batch_id_opt = b.id;
                let version = b.version;
                let is_quarantined = b.status == BatchStatus::Quarantined;

                batches_table = batches_table.child(
                    div()
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < slice_end, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .flex()
                        .items_center()
                        .gap_3()
                        // Col 1: LOTE
                        .child(
                            div()
                                .w(px(120.0))
                                .flex_shrink_0()
                                .overflow_hidden()
                                .child(render_tech_tag(p, b.batch_code.clone())),
                        )
                        // Col 2: UBICACIÓN
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(136.0))
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(b.location_name.clone()),
                        )
                        // Col 3: CADUCIDAD
                        .child(
                            div()
                                .w(px(132.0))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .font_features(tabular_nums())
                                .child(
                                    div()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(16.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child(b.expires_at.clone()),
                                )
                                .child(render_status_badge(p, band_tone, band_icon, band_label)),
                        )
                        // Col 4: ESTADO
                        .child(
                            div()
                                .w(px(136.0))
                                .flex_shrink_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child(status_txt),
                                )
                                .when_some(b.quarantine_reason.clone(), |col, r| {
                                    col.child(
                                        div()
                                            .truncate()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_CAPTION))
                                            .line_height(px(16.0))
                                            .text_color(p.text_muted)
                                            .child(r),
                                    )
                                }),
                        )
                        // Col 5: CANTIDAD
                        .child(
                            div()
                                .w(px(104.0))
                                .flex_shrink_0()
                                .font_family(FONT_DISPLAY)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_SUBHEADING))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(p.text_primary)
                                .text_right()
                                .child(format!("{} {unit}", b.qty_remaining)),
                        )
                        // Col 6: ACCIÓN
                        .child(
                            div()
                                .w(px(124.0))
                                .flex_shrink_0()
                                .flex()
                                .justify_end()
                                .when(can_manage && batch_id_opt.is_some(), |el| {
                                    let batch_id = batch_id_opt.expect("checked Some");
                                    if is_quarantined {
                                        let rid = format!("btn-release-batch-{batch_id}");
                                        el.child(render_button(
                                            p,
                                            ElementId::Name(rid.into()),
                                            None,
                                            "Liberar",
                                            Some(IconName::Check),
                                            ButtonVariant::Secondary,
                                            ButtonSize::Sm,
                                            false,
                                            cx.listener(move |this, _, window, cx| {
                                                this.trigger_release(batch_id, version, window, cx);
                                            }),
                                        ))
                                    } else if b.status == BatchStatus::Active {
                                        let qid = format!("btn-quarantine-batch-{batch_id}");
                                        el.child(render_button(
                                            p,
                                            ElementId::Name(qid.into()),
                                            None,
                                            "Cuarentena",
                                            Some(IconName::Warning),
                                            ButtonVariant::Danger,
                                            ButtonSize::Sm,
                                            false,
                                            cx.listener(move |this, _, window, cx| {
                                                this.open_quarantine_modal(batch_id, version, cx);
                                                this.focus_handle.focus(window, cx);
                                            }),
                                        ))
                                    } else {
                                        el
                                    }
                                }),
                        ),
                );
            }
        }

        let movement_cols = [
            TableColumn::fixed("MOVIMIENTO", 136.0, TableAlign::Left),
            TableColumn::fixed("CAPTURA", 104.0, TableAlign::Left),
            TableColumn::flex("UBICACIÓN / RUTA", 156.0, TableAlign::Left),
            TableColumn::fixed("DELTA", 80.0, TableAlign::Right),
            TableColumn::fixed("MOTIVO", 144.0, TableAlign::Left),
            TableColumn::fixed("FECHA", 148.0, TableAlign::Right),
        ];
        let mut movements_table = div()
            .id("detail-movements-table")
            .flex()
            .flex_col()
            .child(render_table_columns_header(p, &movement_cols));
        let total_movements = data.movements.len();
        if data.movements.is_empty() {
            movements_table = movements_table.child(render_empty_state(
                p,
                IconName::ClipboardText,
                "Sin movimientos registrados",
                None,
            ));
        } else {
            let range = self.movements_pagination.slice_range(total_movements);
            let slice_end = range.end;
            for idx in range {
                let mv = &data.movements[idx];
                let total = slice_end;
                let route = match mv.target_location_name.as_deref() {
                    Some(dst) => format!("{} → {dst}", mv.location_name),
                    None => mv.location_name.clone(),
                };
                let delta_color = if mv.qty_delta > 0 {
                    p.ok_fg
                } else if mv.qty_delta < 0 {
                    p.warning_fg
                } else {
                    p.text_muted
                };
                let delta_text = if mv.qty_delta > 0 {
                    format!("+{}", mv.qty_delta)
                } else {
                    mv.qty_delta.to_string()
                };
                movements_table = movements_table.child(
                    div()
                        .px_3()
                        .py_2()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .hover(move |s| s.bg(p.elevated_bg))
                        .font_features(tabular_nums())
                        .flex()
                        .items_center()
                        .gap_3()
                        // Col 1: MOVIMIENTO
                        .child(
                            div()
                                .w(px(136.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(movement_kind_label(mv.movement_kind)),
                        )
                        // Col 2: CAPTURA
                        .child(
                            div()
                                .w(px(104.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .child(render_tech_tag(p, capture_method_label(mv.capture_method))),
                        )
                        // Col 3: UBICACIÓN / RUTA
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(156.0))
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_secondary)
                                .child(route),
                        )
                        // Col 4: DELTA
                        .child(
                            div()
                                .w(px(80.0))
                                .flex_shrink_0()
                                .font_family(FONT_DISPLAY)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_BODY))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(delta_color)
                                .text_right()
                                .child(delta_text),
                        )
                        // Col 5: MOTIVO
                        .child(
                            div()
                                .w(px(144.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_muted)
                                .child(mv.reason.as_deref().unwrap_or("—").to_string()),
                        )
                        // Col 6: FECHA
                        .child(
                            div()
                                .w(px(148.0))
                                .flex_shrink_0()
                                .truncate()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_muted)
                                .text_right()
                                .child(mv.occurred_at.clone()),
                        ),
                );
            }
        }

        let header_actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_button(
                p,
                "btn-item-detail-back",
                Some("btn-item-detail-back".to_string()),
                "Volver",
                Some(IconName::ArrowLeft),
                ButtonVariant::Secondary,
                ButtonSize::Sm,
                false,
                cx.listener(|this, _, window, cx| {
                    if let Some(handler) = this.on_back.clone() {
                        handler(window, cx);
                    }
                }),
            ));

        let balances_cta = (can_use && data.all_locations.len() >= 2).then(|| {
            render_button(
                p,
                "btn-open-transfer-modal",
                Some("btn-open-transfer-modal".to_string()),
                "Nuevo traslado",
                Some(IconName::ArrowsLeftRight),
                ButtonVariant::Primary,
                ButtonSize::Sm,
                !has_positive_stock,
                cx.listener(|this, _, window, cx| {
                    this.open_transfer_modal(None, cx);
                    this.focus_handle.focus(window, cx);
                }),
            )
            .into_any_element()
        });

        let batch_cta = can_use.then(|| {
            render_button(
                p,
                "btn-open-batch-modal",
                Some("btn-open-batch-modal".to_string()),
                "Ingresar lote",
                Some(IconName::Plus),
                ButtonVariant::Primary,
                ButtonSize::Sm,
                false,
                cx.listener(|this, _, window, cx| {
                    this.open_batch_intake_modal(cx);
                    this.focus_handle.focus(window, cx);
                }),
            )
            .into_any_element()
        });

        let modal = if self.host_renders_modals {
            None
        } else {
            match self.active_modal {
                Some(ItemDetailModal::Transfer) => {
                    Some(self.render_transfer_modal(p, data, cx).into_any_element())
                }
                Some(ItemDetailModal::BatchIntake) => Some(
                    self.render_batch_intake_modal(p, data, cx)
                        .into_any_element(),
                ),
                Some(ItemDetailModal::Quarantine { batch_id, version }) => Some(
                    self.render_quarantine_modal(p, batch_id, version, cx)
                        .into_any_element(),
                ),
                None => None,
            }
        };

        div()
            .id("item-detail-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .size_full()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .text_color(p.text_primary)
            .child(
                div()
                    .id("item-detail-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .child(render_page_header(
                        p,
                        data.item.name.clone(),
                        Some("Ficha técnica de existencias, lotes, traslados e historial de movimientos.".into()),
                        Some(header_actions.into_any_element()),
                    ))
                    .child(kpi_strip)
                    .when(self.active_modal.is_none() && self.on_toast.is_none(), |el| {
                        el.when_some(self.feedback.clone(), |el2, msg| {
                            el2.child(render_feedback_banner(p, None, msg))
                        })
                    })
                    .child(self.render_overview_panel(p, data, cx))
                    .child(render_section_panel_flush(
                        p,
                        "detail-balances-section",
                        None,
                        "Saldos por ubicación",
                        Some("Existencias actuales y traslados entre ubicaciones del almacén.".into()),
                        balances_cta,
                        {
                            let on_size = self.on_page_size_change.clone();
                            div()
                                .flex()
                                .flex_col()
                                .child(render_table_scroll_wrap(
                                    "detail-balances-scroll",
                                    table_min_width_px(&balance_cols, 0.0),
                                    balances_table.into_any_element(),
                                ))
                                .child(render_table_pagination(
                                    p,
                                    "detail-balances-pagination",
                                    self.balances_pagination,
                                    total_balances,
                                    cx.listener(move |this, page, _, cx| {
                                        this.balances_pagination.set_page(*page, total_balances);
                                        cx.notify();
                                    }),
                                    cx.listener(move |this, size, window, cx| {
                                        this.set_page_size(*size, cx);
                                        if let Some(cb) = &on_size {
                                            cb(*size, window, cx);
                                        }
                                    }),
                                ))
                                .into_any_element()
                        },
                    ))
                    .when(is_expirable, |el| {
                        let on_size = self.on_page_size_change.clone();
                        el.child(render_section_panel_flush(
                            p,
                            "fefo-batches-section",
                            Some("fefo-batches-section".to_string()),
                            "Lotes FEFO e ingreso con vencimiento",
                            Some("Orden automático por fecha de caducidad más próxima.".into()),
                            batch_cta,
                            div()
                                .flex()
                                .flex_col()
                                .child(render_table_scroll_wrap(
                                    "detail-batches-scroll",
                                    table_min_width_px(&batch_cols, 0.0),
                                    batches_table.into_any_element(),
                                ))
                                .child(render_table_pagination(
                                    p,
                                    "detail-batches-pagination",
                                    self.batches_pagination,
                                    total_batches,
                                    cx.listener(move |this, page, _, cx| {
                                        this.batches_pagination.set_page(*page, total_batches);
                                        cx.notify();
                                    }),
                                    cx.listener(move |this, size, window, cx| {
                                        this.set_page_size(*size, cx);
                                        if let Some(cb) = &on_size {
                                            cb(*size, window, cx);
                                        }
                                    }),
                                ))
                                .into_any_element(),
                        ))
                    })
                    .child(render_section_panel_flush(
                        p,
                        "detail-movements-section",
                        None,
                        format!("Historial de movimientos ({})", data.movements.len()),
                        Some("Registro cronológico de entradas, salidas y traslados.".into()),
                        None,
                        {
                            let on_size = self.on_page_size_change.clone();
                            div()
                                .flex()
                                .flex_col()
                                .child(render_table_scroll_wrap(
                                    "detail-movements-scroll",
                                    table_min_width_px(&movement_cols, 0.0),
                                    movements_table.into_any_element(),
                                ))
                                .child(render_table_pagination(
                                    p,
                                    "detail-movements-pagination",
                                    self.movements_pagination,
                                    total_movements,
                                    cx.listener(move |this, page, _, cx| {
                                        this.movements_pagination.set_page(*page, total_movements);
                                        cx.notify();
                                    }),
                                    cx.listener(move |this, size, window, cx| {
                                        this.set_page_size(*size, cx);
                                        if let Some(cb) = &on_size {
                                            cb(*size, window, cx);
                                        }
                                    }),
                                ))
                                .into_any_element()
                        },
                    )),
            )
            .when_some(modal, |root, modal_el| root.child(modal_el))
    }
}

fn spec_cell(p: WarehousePalette, label: &'static str, value: gpui::AnyElement) -> impl IntoElement {
    div()
        .flex_1()
        .min_w(px(185.0))
        .p_2p5()
        .rounded_sm()
        .border_1()
        .border_color(p.border_subtle)
        .bg(p.elevated_bg)
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .font_family(FONT_UI)
                .text_size(px(TYPE_CAPTION))
                .line_height(px(16.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.text_muted)
                .child(label),
        )
        .child(value)
}

fn spec_text(p: WarehousePalette, text: &str) -> impl IntoElement {
    div()
        .min_w_0()
        .truncate()
        .font_family(FONT_UI)
        .font_features(tabular_nums())
        .text_size(px(TYPE_BODY))
        .line_height(px(24.0))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(p.text_primary)
        .child(text.to_string())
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

fn movement_kind_label(kind: MovementKind) -> &'static str {
    match kind {
        MovementKind::PurchaseIn => "Compra entrada",
        MovementKind::UsageOut => "Consumo",
        MovementKind::SaleOut => "Venta",
        MovementKind::TransferOut => "Traslado salida",
        MovementKind::TransferIn => "Traslado entrada",
        MovementKind::CycleCountAdjustment => "Conteo cíclico",
        MovementKind::WasteExpired => "Merma caducada",
        MovementKind::WasteDamaged => "Merma dañada",
        MovementKind::Shrinkage => "Faltante",
        MovementKind::ReturnIn => "Devolución",
        MovementKind::AssetStatusChange => "Estado activo",
    }
}

fn capture_method_label(method: CaptureMethod) -> &'static str {
    match method {
        CaptureMethod::Manual => "Manual",
        CaptureMethod::Barcode => "Código barras",
        CaptureMethod::Qr => "QR",
        CaptureMethod::RfidUhf => "RFID UHF",
        CaptureMethod::RfidNfc => "RFID NFC",
        CaptureMethod::ExternalApi => "API externa",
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

fn available_qty_at(data: &ItemDetailData, location_id: Uuid) -> u32 {
    data.balances
        .iter()
        .find(|b| b.location_id == location_id)
        .map_or(0, |b| b.folded_qty)
}

fn first_positive_source(data: &ItemDetailData) -> Option<Uuid> {
    data.balances
        .iter()
        .find(|b| b.folded_qty > 0)
        .map(|b| b.location_id)
}
