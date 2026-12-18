use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{
    BatchStatus, CaptureMethod, ExpiryBand, ItemKind, MovementKind, RfidTagStatus, RfidTagType,
    RfidTargetType, WorkspacePermissions,
};
use uuid::Uuid;

use crate::catalog_view::CatalogItemVm;
use crate::components::{
    ButtonSize, ButtonVariant, StatusTone, render_button, render_empty_state,
    render_feedback_banner, render_kpi_tile, render_page_header, render_section_panel,
    render_section_panel_flush, render_status_badge, render_table_header, render_tech_tag,
    render_text_field,
};
use crate::dashboard::unit_label_es;
use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::IconName;
use crate::theme::{
    TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEADING, WarehousePalette, active_palette, tabular_nums,
};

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

/// Detailed Item View (`Ficha de Artículo`) showing balances, FEFO batches, quarantine,
/// `transfer_out` moves, compact batch intake, Multi-UOMs, RFID tags, and Kardex history.
pub struct ItemDetailView {
    focus_handle: FocusHandle,
    data: Option<ItemDetailData>,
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
    feedback: Option<SharedString>,
    on_transfer: Option<TransferOutHandler>,
    on_batch_intake: Option<BatchIntakeHandler>,
    on_quarantine_batch: Option<QuarantineBatchHandler>,
    on_release_batch: Option<ReleaseBatchHandler>,
    on_back: Option<ItemDetailBackHandler>,
    on_fetch_photo: Option<FetchItemPhotoHandler>,
}

impl ItemDetailView {
    #[must_use]
    pub fn new(data: Option<ItemDetailData>, cx: &mut Context<Self>) -> Self {
        let mut view = Self {
            focus_handle: cx.focus_handle(),
            data: None,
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
            feedback: None,
            on_transfer: None,
            on_batch_intake: None,
            on_quarantine_batch: None,
            on_release_batch: None,
            on_back: None,
            on_fetch_photo: None,
        };
        if let Some(d) = data {
            view.set_data_internal(d);
        }
        view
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

    pub fn replace_data(&mut self, data: ItemDetailData, cx: &mut Context<Self>) {
        self.set_data_internal(data);
        cx.notify();
    }

    /// Pre-populates the compact «Ingresar lote con vencimiento» form (reused from Conteo Rápido).
    pub fn prepare_batch_intake(
        &mut self,
        location_id: Uuid,
        suggested_qty: u32,
        cx: &mut Context<Self>,
    ) {
        self.intake_loc = Some(location_id);
        self.intake_qty = suggested_qty.max(1).to_string();
        self.focus_field = ItemDetailFocusField::BatchCode;
        self.feedback = None;
        cx.notify();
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
        self.feedback = message;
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
        cx.notify();
    }

    pub fn set_intake_location(&mut self, location_id: Uuid, cx: &mut Context<Self>) {
        self.intake_loc = Some(location_id);
        cx.notify();
    }

    pub fn submit_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ref data) = self.data else {
            return false;
        };
        if !data.permissions.can_use() {
            self.feedback = Some("Sin permiso 'inventory_use' para registrar traslados.".into());
            cx.notify();
            return false;
        }
        let Some(src) = self.transfer_src_loc else {
            self.feedback = Some("Selecciona una ubicación de origen.".into());
            cx.notify();
            return false;
        };
        let Some(dst) = self.transfer_dst_loc else {
            self.feedback = Some("Selecciona una ubicación de destino.".into());
            cx.notify();
            return false;
        };
        if src == dst {
            self.feedback = Some("Origen y destino deben ser ubicaciones distintas.".into());
            cx.notify();
            return false;
        }
        let Ok(qty) = self.transfer_qty.trim().parse::<u32>() else {
            self.feedback = Some("Cantidad a trasladar debe ser un entero positivo.".into());
            cx.notify();
            return false;
        };
        if qty == 0 {
            self.feedback = Some("Cantidad a trasladar debe ser mayor que 0.".into());
            cx.notify();
            return false;
        }

        let req = TransferOutRequest {
            item_id: data.item.id,
            source_location_id: src,
            target_location_id: dst,
            qty,
            reason: non_empty(&self.transfer_reason),
        };
        self.feedback = None;
        self.transfer_reason.clear();
        cx.notify();

        if let Some(handler) = self.on_transfer.clone() {
            handler(req, window, cx);
        }
        true
    }

    pub fn submit_batch_intake(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(ref data) = self.data else {
            return false;
        };
        if !data.permissions.can_use() {
            self.feedback = Some("Sin permiso 'inventory_use' para ingresar lotes.".into());
            cx.notify();
            return false;
        }
        if data.item.item_kind != ItemKind::ExpirableConsumable {
            self.feedback =
                Some("El ingreso con lote aplica únicamente a consumibles caducables.".into());
            cx.notify();
            return false;
        }
        let Some(location_id) = self.intake_loc else {
            self.feedback = Some("Selecciona la ubicación de destino del lote.".into());
            cx.notify();
            return false;
        };
        let batch_code = self.intake_batch_code.trim().to_string();
        let expires_at = self.intake_expires_at.trim().to_string();
        if batch_code.is_empty() || !is_valid_iso_date(&expires_at) {
            self.feedback = Some(
                "Ingresa código de lote no vacío y fecha de caducidad válida (AAAA-MM-DD)."
                    .into(),
            );
            cx.notify();
            return false;
        }
        let Ok(qty) = self.intake_qty.trim().parse::<u32>() else {
            self.feedback = Some("La cantidad del lote debe ser un entero positivo.".into());
            cx.notify();
            return false;
        };
        if qty == 0 {
            self.feedback = Some("La cantidad del lote debe ser mayor que 0.".into());
            cx.notify();
            return false;
        }

        let req = BatchIntakeRequest {
            item_id: data.item.id,
            location_id,
            qty,
            batch_code,
            expires_at,
            reason: non_empty(&self.intake_reason),
        };
        self.feedback = None;
        self.intake_batch_code.clear();
        self.intake_expires_at.clear();
        self.intake_reason.clear();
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
        let Some(ref data) = self.data else {
            return false;
        };
        if !data.permissions.can_manage() {
            self.feedback =
                Some("Sin permiso 'inventory_manage' para poner lotes en cuarentena.".into());
            cx.notify();
            return false;
        }
        let reason = self.quarantine_reason.trim().to_string();
        if reason.is_empty() {
            self.feedback =
                Some("El motivo de cuarentena es obligatorio antes de confirmar.".into());
            cx.notify();
            return false;
        }
        let req = QuarantineBatchRequest {
            item_id: data.item.id,
            batch_id,
            expected_version,
            reason,
        };
        self.feedback = None;
        self.quarantine_reason.clear();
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
            self.feedback =
                Some("Sin permiso 'inventory_manage' para liberar lotes de cuarentena.".into());
            cx.notify();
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

    fn set_data_internal(&mut self, data: ItemDetailData) {
        if self.transfer_src_loc.is_none() {
            self.transfer_src_loc = data
                .balances
                .first()
                .map(|b| b.location_id)
                .or_else(|| data.all_locations.first().map(|(id, _)| *id));
        }
        if self.transfer_dst_loc.is_none() {
            self.transfer_dst_loc = data
                .all_locations
                .iter()
                .map(|(id, _)| *id)
                .find(|id| Some(*id) != self.transfer_src_loc);
        }
        if self.intake_loc.is_none() {
            self.intake_loc = data
                .item
                .default_location_id
                .or_else(|| data.all_locations.first().map(|(id, _)| *id));
        }
        self.data = Some(data);
    }

    fn active_field_mut(&mut self) -> Option<&mut String> {
        match self.focus_field {
            ItemDetailFocusField::None => None,
            ItemDetailFocusField::TransferQty => Some(&mut self.transfer_qty),
            ItemDetailFocusField::TransferReason => Some(&mut self.transfer_reason),
            ItemDetailFocusField::BatchCode => Some(&mut self.intake_batch_code),
            ItemDetailFocusField::BatchExpiresAt => Some(&mut self.intake_expires_at),
            ItemDetailFocusField::BatchQty => Some(&mut self.intake_qty),
            ItemDetailFocusField::BatchReason => Some(&mut self.intake_reason),
            ItemDetailFocusField::QuarantineReason => Some(&mut self.quarantine_reason),
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus_field == ItemDetailFocusField::None {
            return;
        }
        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.focus_field = ItemDetailFocusField::None;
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
            match self.focus_field {
                ItemDetailFocusField::TransferQty | ItemDetailFocusField::TransferReason => {
                    self.submit_transfer(window, cx);
                }
                ItemDetailFocusField::BatchCode
                | ItemDetailFocusField::BatchExpiresAt
                | ItemDetailFocusField::BatchQty
                | ItemDetailFocusField::BatchReason => {
                    self.submit_batch_intake(window, cx);
                }
                _ => {}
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

    #[allow(clippy::too_many_arguments)]
    fn render_input(
        &self,
        p: WarehousePalette,
        id: &'static str,
        label: &'static str,
        value: &str,
        placeholder: &'static str,
        target: ItemDetailFocusField,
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
}

impl Focusable for ItemDetailView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ItemDetailView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        let sku_tag = data.item.sku.as_deref().unwrap_or("SIN SKU").to_string();
        let photo_badge = match (data.item.photo_media_id, data.photo_local_path.as_deref()) {
            (Some(_), Some(path)) => format!("Fotografía en caché: {path}"),
            (Some(_), None) => "Fotografía disponible en el servidor".to_string(),
            (None, _) => "Sin fotografía asignada".to_string(),
        };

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
                "detail-kpi-kardex",
                None,
                "MOVIMIENTOS · RFID",
                format!("{} · {}", data.movements.len(), data.rfid_tags.len()),
                Some("Historial Kardex inmutable".into()),
                IconName::Broadcast,
                StatusTone::Neutral,
                false,
                None,
            ));

        let mut balances_table = div()
            .id("detail-balances-table")
            .border_t_1()
            .border_color(p.border_subtle)
            .flex()
            .flex_col()
            .child(render_table_header(p, "UBICACIÓN", "EXISTENCIA"));
        if data.balances.is_empty() {
            balances_table = balances_table.child(render_empty_state(
                p,
                IconName::MapPin,
                "Sin saldos por ubicación",
                None,
            ));
        } else {
            let total = data.balances.len();
            for (idx, bal) in data.balances.iter().enumerate() {
                balances_table = balances_table.child(
                    div()
                        .px_3()
                        .py_2()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .font_features(tabular_nums())
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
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
                                .flex_shrink_0()
                                .font_family(FONT_DISPLAY)
                                .text_size(px(TYPE_SUBHEADING))
                                .line_height(px(24.0))
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(p.text_primary)
                                .child(format!("{} {unit}", bal.folded_qty)),
                        ),
                );
            }
        }

        let mut batches_table = div()
            .id("detail-batches-table")
            .border_t_1()
            .border_color(p.border_subtle)
            .flex()
            .flex_col()
            .child(render_table_header(p, "LOTE · UBICACIÓN · CADUCIDAD", "CANTIDAD · ACCIÓN"));
        if data.batches.is_empty() {
            batches_table = batches_table.child(render_empty_state(
                p,
                IconName::Clock,
                "Sin lotes registrados",
                None,
            ));
        } else {
            let total = data.batches.len();
            for (idx, b) in data.batches.iter().enumerate() {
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
                let can_manage = data.permissions.can_manage();

                batches_table = batches_table.child(
                    div()
                        .px_3()
                        .py_2p5()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .font_features(tabular_nums())
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .font_family(FONT_UI)
                                                .text_size(px(TYPE_BODY))
                                                .line_height(px(24.0))
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(p.text_primary)
                                                .child(format!(
                                                    "{} · {} · Vence {}",
                                                    b.batch_code, b.location_name, b.expires_at
                                                )),
                                        )
                                        .child(render_status_badge(
                                            p, band_tone, band_icon, band_label,
                                        )),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_muted)
                                        .child(format!(
                                            "Estado: {status_txt}{}",
                                            b.quarantine_reason
                                                .as_deref()
                                                .map(|r| format!(" ({r})"))
                                                .unwrap_or_default()
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .font_family(FONT_DISPLAY)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_SUBHEADING))
                                        .line_height(px(24.0))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(p.text_primary)
                                        .child(format!("{} {unit}", b.qty_remaining)),
                                )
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
                                                this.trigger_quarantine(
                                                    batch_id, version, window, cx,
                                                );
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

        let mut kardex_table = div()
            .id("detail-kardex-table")
            .flex()
            .flex_col()
            .child(render_table_header(p, "MOVIMIENTO · RUTA · DELTA", "FECHA"));
        if data.movements.is_empty() {
            kardex_table = kardex_table.child(render_empty_state(
                p,
                IconName::ClipboardText,
                "Sin movimientos registrados en Kardex",
                None,
            ));
        } else {
            let total = data.movements.len();
            for (idx, mv) in data.movements.iter().enumerate() {
                let route = match mv.target_location_name.as_deref() {
                    Some(dst) => format!("{} -> {dst}", mv.location_name),
                    None => mv.location_name.clone(),
                };
                kardex_table = kardex_table.child(
                    div()
                        .px_3()
                        .py_2()
                        .when(idx + 1 < total, |r| {
                            r.border_b_1().border_color(p.border_subtle)
                        })
                        .font_features(tabular_nums())
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_primary)
                                .child(format!(
                                    "{} ({}) · {route} · Δ {}{}",
                                    movement_kind_label(mv.movement_kind),
                                    capture_method_label(mv.capture_method),
                                    mv.qty_delta,
                                    mv.reason
                                        .as_deref()
                                        .map(|r| format!(" · {r}"))
                                        .unwrap_or_default()
                                )),
                        )
                        .child(
                            div()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_muted)
                                .child(mv.occurred_at.clone()),
                        ),
                );
            }
        }

        let is_expirable = data.item.item_kind == ItemKind::ExpirableConsumable;
        let can_use = data.permissions.can_use();
        let can_manage = data.permissions.can_manage();
        let photo_id = data.item.photo_media_id;
        let needs_photo_download = photo_id.is_some() && data.photo_local_path.is_none();

        let header_actions = div()
            .flex()
            .items_center()
            .gap_2()
            .child(render_tech_tag(p, sku_tag))
            .child(render_button(
                p,
                "btn-item-detail-back",
                None,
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

        let balances_body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(balances_table)
            .when(can_use, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_end()
                        .gap_2()
                        .child(self.render_input(
                            p,
                            "transfer-field-qty",
                            "Cantidad traslado",
                            &self.transfer_qty,
                            "1",
                            ItemDetailFocusField::TransferQty,
                            cx,
                        ))
                        .child(self.render_input(
                            p,
                            "transfer-field-reason",
                            "Motivo",
                            &self.transfer_reason,
                            "Reposición estantería",
                            ItemDetailFocusField::TransferReason,
                            cx,
                        ))
                        .child(render_button(
                            p,
                            "btn-submit-transfer",
                            None,
                            "Confirmar traslado",
                            Some(IconName::ArrowsLeftRight),
                            ButtonVariant::Ink,
                            ButtonSize::Sm,
                            false,
                            cx.listener(|this, _, window, cx| {
                                this.submit_transfer(window, cx);
                            }),
                        )),
                )
            })
            .into_any_element();

        div()
            .id("item-detail-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .text_color(p.text_primary)
            .child(render_page_header(
                p,
                data.item.name.clone(),
                Some("Ficha técnica de saldos, lotes FEFO, traslados y Kardex.".into()),
                Some(header_actions.into_any_element()),
            ))
            .child(kpi_strip)
            .child(
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .rounded_sm()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2()
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(20.0))
                            .text_color(p.text_muted)
                            .child(crate::icons::icon(IconName::Camera, 16.0, p.text_muted))
                            .child(div().flex_1().min_w_0().truncate().child(photo_badge)),
                    )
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
                    }),
            )
            .when_some(self.feedback.clone(), |el, msg| {
                el.child(render_feedback_banner(p, None, msg))
            })
            .child(render_section_panel(
                p,
                "detail-balances-section",
                None,
                "Saldos por ubicación y traslados",
                Some("Traslados entre ubicaciones del almacén.".into()),
                None,
                balances_body,
            ))
            .when(is_expirable, |el| {
                let fefo_body = div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(can_use, |sec| {
                        sec.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_end()
                                .gap_2()
                                .child(self.render_input(
                                    p,
                                    "intake-field-batch-code",
                                    "Código lote *",
                                    &self.intake_batch_code,
                                    "LOT-2026-01",
                                    ItemDetailFocusField::BatchCode,
                                    cx,
                                ))
                                .child(self.render_input(
                                    p,
                                    "intake-field-expires-at",
                                    "Caducidad (AAAA-MM-DD) *",
                                    &self.intake_expires_at,
                                    "2027-06-30",
                                    ItemDetailFocusField::BatchExpiresAt,
                                    cx,
                                ))
                                .child(self.render_input(
                                    p,
                                    "intake-field-qty",
                                    "Cantidad *",
                                    &self.intake_qty,
                                    "1",
                                    ItemDetailFocusField::BatchQty,
                                    cx,
                                ))
                                .child(render_button(
                                    p,
                                    "btn-submit-batch-intake",
                                    None,
                                    "Ingresar lote con vencimiento",
                                    Some(IconName::Plus),
                                    ButtonVariant::Primary,
                                    ButtonSize::Sm,
                                    false,
                                    cx.listener(|this, _, window, cx| {
                                        this.submit_batch_intake(window, cx);
                                    }),
                                )),
                        )
                    })
                    .when(can_manage, |sec| {
                        sec.child(self.render_input(
                            p,
                            "batch-quarantine-reason",
                            "Motivo para cuarentena",
                            &self.quarantine_reason,
                            "Obligatorio al poner en cuarentena",
                            ItemDetailFocusField::QuarantineReason,
                            cx,
                        ))
                    })
                    .child(batches_table)
                    .into_any_element();

                el.child(render_section_panel(
                    p,
                    "fefo-batches-section",
                    Some("fefo-batches-section".to_string()),
                    "Lotes FEFO e ingreso con vencimiento",
                    Some("Orden automático por fecha de caducidad más próxima.".into()),
                    None,
                    fefo_body,
                ))
            })
            .child(render_section_panel_flush(
                p,
                "detail-kardex-section",
                None,
                format!(
                    "Historial Kardex ({}) · RFID vinculados ({})",
                    data.movements.len(),
                    data.rfid_tags.len()
                ),
                Some("Registro histórico inmutable de entradas, salidas y traslados.".into()),
                None,
                kardex_table.into_any_element(),
            ))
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

fn is_valid_iso_date(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && raw[0..4].parse::<u16>().is_ok()
        && matches!(raw[5..7].parse::<u8>(), Ok(1..=12))
        && matches!(raw[8..10].parse::<u8>(), Ok(1..=31))
}
