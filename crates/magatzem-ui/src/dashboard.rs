use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{
    CountingUnit, ItemKind, StockStatus, StockThresholds, derive_stock_status,
    suggested_restock_qty,
};
use uuid::Uuid;

use crate::theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

/// Callback invoked when the operator triggers `-1` or `+1` on a dashboard row.
pub type QuickAdjustHandler = Arc<dyn Fn(QuickAdjustRequest, &mut Window, &mut App) + Send + Sync>;

/// Optional callback translating raw desktop keystrokes into a decoded HID scan string.
pub type HidKeyHandler = Arc<dyn Fn(&KeyDownEvent) -> Option<String> + Send + Sync>;

/// Non-color-alone status indicator (`icon + label`) required for all stock states.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatusBadge {
    pub icon: &'static str,
    pub label: &'static str,
}

/// Maps `StockStatus` to an explicit icon and Spanish label (never color alone).
#[must_use]
pub const fn status_badge(status: StockStatus) -> StatusBadge {
    match status {
        StockStatus::OutOfStock => StatusBadge {
            icon: "✕",
            label: "Agotado",
        },
        StockStatus::LowStock => StatusBadge {
            icon: "▲",
            label: "Bajo mínimo",
        },
        StockStatus::Ok => StatusBadge {
            icon: "✓",
            label: "En orden",
        },
    }
}

/// Spanish singular/plural unit label for row quantities.
#[must_use]
pub const fn unit_label_es(unit: CountingUnit, qty: u32) -> &'static str {
    let (singular, plural) = match unit {
        CountingUnit::Unit => ("u.", "u."),
        CountingUnit::Box => ("caja", "cajas"),
        CountingUnit::Pack => ("paq.", "paq."),
        CountingUnit::Bottle => ("bot.", "bot."),
        CountingUnit::Roll => ("rollo", "rollos"),
        CountingUnit::Set => ("juego", "juegos"),
        CountingUnit::Kit => ("kit", "kits"),
        CountingUnit::Tray => ("band.", "band."),
    };
    if qty == 1 { singular } else { plural }
}

/// Actionable top-band alert counters rendered on the Daily Status Dashboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DashboardAlertCounts {
    pub out_of_stock: usize,
    pub low_stock: usize,
    pub expired: usize,
    pub expiring_30d: usize,
    pub open_incidents: usize,
    pub pending_review: usize,
}

/// Active warehouse location option shown in the filter strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardLocationOption {
    pub id: Uuid,
    pub name: String,
}

/// Single folded item-location row rendered by `DailyDashboardView`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardRowViewModel {
    pub item_id: Uuid,
    pub sku: Option<String>,
    pub barcode: Option<String>,
    pub name: String,
    pub item_kind: ItemKind,
    pub category: String,
    pub base_unit: CountingUnit,
    pub location_id: Option<Uuid>,
    pub location_name: Option<String>,
    pub accepted_qty: u32,
    pub pending_delta: i64,
    pub folded_qty: u32,
    pub item_total_folded_qty: u32,
    pub min_stock: u32,
    pub par_level: u32,
    pub stock_status: StockStatus,
    pub suggested_restock_qty: u32,
    pub has_expired_batch: bool,
    pub has_expiring_30d_batch: bool,
}

/// Complete dashboard state delivered asynchronously to `DailyDashboardView`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DashboardData {
    pub workspace_name: String,
    pub locations: Vec<DashboardLocationOption>,
    pub alerts: DashboardAlertCounts,
    pub pending_review_item_ids: Vec<Uuid>,
    pub pending_review_summary: Option<String>,
    pub rows: Vec<DashboardRowViewModel>,
}

/// Quick `-1`/`+1` stock adjustment request emitted to the application service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickAdjustRequest {
    pub item_id: Uuid,
    pub location_id: Uuid,
    pub qty_delta: i32,
}

/// Top-band clickable alert filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlertFilter {
    #[default]
    All,
    OutOfStock,
    LowStock,
    Expired,
    Expiring30d,
    PendingReview,
}

/// Active client-side filter state for `DailyDashboardView`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DashboardFilterState {
    pub search_query: String,
    pub location_id: Option<Uuid>,
    pub item_kind: Option<ItemKind>,
    pub alert_filter: AlertFilter,
}

/// Daily Status Dashboard view (`Tablero de Estado Diario`) built with GPUI `0.3.0` and `laws-of-ux`.
///
/// Sources:
/// - https://gpui.rs/docs/concepts/overview/
/// - https://docs.rs/gpui/0.3.0/gpui/struct.FontFeatures.html
pub struct DailyDashboardView {
    focus_handle: FocusHandle,
    palette: WarehousePalette,
    data: DashboardData,
    filters: DashboardFilterState,
    loading: bool,
    fatal_error: Option<SharedString>,
    feedback_banner: Option<SharedString>,
    on_adjust: Option<QuickAdjustHandler>,
    on_hid_key: Option<HidKeyHandler>,
}

impl DailyDashboardView {
    /// Creates a new Daily Status Dashboard view with initial data.
    #[must_use]
    pub fn new(data: DashboardData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            palette: WarehousePalette::dark(),
            data,
            filters: DashboardFilterState::default(),
            loading: false,
            fatal_error: None,
            feedback_banner: None,
            on_adjust: None,
            on_hid_key: None,
        }
    }

    /// Attaches the asynchronous `-1`/`+1` adjustment handler.
    #[must_use]
    pub fn with_on_adjust(mut self, handler: QuickAdjustHandler) -> Self {
        self.on_adjust = Some(handler);
        self
    }

    /// Attaches a HID keyboard burst decoder hook for barcode/QR scanner input.
    #[must_use]
    pub fn with_on_hid_key(mut self, handler: HidKeyHandler) -> Self {
        self.on_hid_key = Some(handler);
        self
    }

    /// Replaces the dashboard snapshot with authoritative data from SQLite.
    pub fn replace_data(&mut self, data: DashboardData, cx: &mut Context<Self>) {
        if self.filters.alert_filter == AlertFilter::PendingReview
            && data.alerts.pending_review == 0
        {
            self.filters.alert_filter = AlertFilter::All;
        }
        if self.filters.alert_filter == AlertFilter::Expired && data.alerts.expired == 0 {
            self.filters.alert_filter = AlertFilter::All;
        }
        self.loading = false;
        self.fatal_error = None;
        self.data = data;
        cx.notify();
    }

    /// Updates whether the initial local SQLite load is still running.
    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.loading = loading;
        cx.notify();
    }

    /// Sets or clears a fatal startup error banner (preserved across Escape / scans).
    pub fn set_fatal_error(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.loading = false;
        self.fatal_error = message;
        cx.notify();
    }

    /// Returns the active fatal startup error banner, if any.
    #[must_use]
    pub fn fatal_error(&self) -> Option<&str> {
        self.fatal_error.as_deref()
    }

    /// Sets or clears a visible feedback/error banner.
    pub fn set_feedback(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        self.feedback_banner = message;
        cx.notify();
    }

    /// Updates the text search query (SKU, barcode, name, category, or location).
    pub fn set_search_query(&mut self, query: impl Into<String>, cx: &mut Context<Self>) {
        self.filters.search_query = query.into();
        cx.notify();
    }

    /// Updates the active location filter (`None` shows all locations).
    pub fn set_location_filter(&mut self, location_id: Option<Uuid>, cx: &mut Context<Self>) {
        self.filters.location_id = location_id;
        cx.notify();
    }

    /// Updates the active `ItemKind` filter (`None` shows all kinds).
    pub fn set_item_kind_filter(&mut self, item_kind: Option<ItemKind>, cx: &mut Context<Self>) {
        self.filters.item_kind = item_kind;
        cx.notify();
    }

    /// Updates or toggles the active top-band alert filter.
    pub fn set_alert_filter(&mut self, alert_filter: AlertFilter, cx: &mut Context<Self>) {
        if self.filters.alert_filter == alert_filter && alert_filter != AlertFilter::All {
            self.filters.alert_filter = AlertFilter::All;
        } else {
            self.filters.alert_filter = alert_filter;
        }
        cx.notify();
    }

    /// Returns a read-only reference to the current dashboard data.
    #[must_use]
    pub fn data(&self) -> &DashboardData {
        &self.data
    }

    /// Returns the active filter state.
    #[must_use]
    pub fn filters(&self) -> &DashboardFilterState {
        &self.filters
    }

    /// Returns the current feedback banner, if any.
    #[must_use]
    pub fn feedback_banner(&self) -> Option<&str> {
        self.feedback_banner.as_deref()
    }

    /// Returns rows matching the active search, location, `item_kind`, and alert filters.
    #[must_use]
    pub fn filtered_rows(&self) -> Vec<&DashboardRowViewModel> {
        let needle = self.filters.search_query.trim().to_lowercase();
        self.data
            .rows
            .iter()
            .filter(|row| {
                self.filters
                    .location_id
                    .is_none_or(|loc| row.location_id == Some(loc))
            })
            .filter(|row| {
                self.filters
                    .item_kind
                    .is_none_or(|kind| row.item_kind == kind)
            })
            .filter(|row| match self.filters.alert_filter {
                AlertFilter::All => true,
                AlertFilter::PendingReview => self.data.pending_review_item_ids.contains(&row.item_id),
                AlertFilter::OutOfStock => row.stock_status == StockStatus::OutOfStock,
                AlertFilter::LowStock => row.stock_status == StockStatus::LowStock,
                AlertFilter::Expired => row.has_expired_batch,
                AlertFilter::Expiring30d => row.has_expiring_30d_batch,
            })
            .filter(|row| {
                if needle.is_empty() {
                    return true;
                }
                row.name.to_lowercase().contains(&needle)
                    || row.category.to_lowercase().contains(&needle)
                    || row
                        .location_name
                        .as_deref()
                        .is_some_and(|l| l.to_lowercase().contains(&needle))
                    || row
                        .sku
                        .as_deref()
                        .is_some_and(|s| s.to_lowercase().contains(&needle))
                    || row
                        .barcode
                        .as_deref()
                        .is_some_and(|b| b.to_lowercase().contains(&needle))
            })
            .collect()
    }

    /// Applies immediate optimistic `-1`/`+1` feedback (Doherty Threshold <100 ms) and emits
    /// `QuickAdjustRequest` to the background SQLite worker, blocking negative stock upfront.
    pub fn trigger_quick_adjust(
        &mut self,
        item_id: Uuid,
        location_id: Option<Uuid>,
        qty_delta: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if qty_delta != -1 && qty_delta != 1 {
            self.feedback_banner =
                Some("Solo se permiten ajustes rápidos de -1 o +1 desde el tablero.".into());
            cx.notify();
            return false;
        }

        let Some(location_id) = location_id else {
            self.feedback_banner =
                Some("Asigna una ubicación al artículo antes de registrar movimientos.".into());
            cx.notify();
            return false;
        };

        let Some(target_idx) = self
            .data
            .rows
            .iter()
            .position(|r| r.item_id == item_id && r.location_id == Some(location_id))
        else {
            self.feedback_banner = Some("Artículo o ubicación no encontrado en el tablero.".into());
            cx.notify();
            return false;
        };

        if qty_delta > 0 && self.data.rows[target_idx].item_kind == ItemKind::ExpirableConsumable {
            self.feedback_banner = Some(
                "Los consumibles caducables requieren lote y fecha de caducidad para ingresos (+1)."
                    .into(),
            );
            cx.notify();
            return false;
        }

        let current_folded = i64::from(self.data.rows[target_idx].folded_qty);
        let next_folded_i64 = current_folded + i64::from(qty_delta);
        if next_folded_i64 < 0 {
            self.feedback_banner = Some(
                format!(
                    "Saldo insuficiente en '{}': no puede quedar por debajo de 0.",
                    self.data.rows[target_idx].name
                )
                .into(),
            );
            cx.notify();
            return false;
        }

        if next_folded_i64 > i64::from(magatzem_core::MAX_BASE_QTY) {
            self.feedback_banner = Some("El ajuste excede el límite máximo entero permitido.".into());
            cx.notify();
            return false;
        }

        let next_folded = u32::try_from(next_folded_i64).unwrap_or(0);
        self.data.rows[target_idx].folded_qty = next_folded;
        self.data.rows[target_idx].pending_delta += i64::from(qty_delta);

        let total_folded_u64: u64 = self
            .data
            .rows
            .iter()
            .filter(|r| r.item_id == item_id)
            .map(|r| u64::from(r.folded_qty))
            .sum();
        let next_total =
            u32::try_from(total_folded_u64.min(u64::from(u32::MAX))).unwrap_or(u32::MAX);

        for row in &mut self.data.rows {
            if row.item_id == item_id {
                row.item_total_folded_qty = next_total;
                if let Ok(thresholds) = StockThresholds::new(row.min_stock, row.par_level) {
                    row.stock_status = derive_stock_status(next_total, thresholds);
                    row.suggested_restock_qty = suggested_restock_qty(next_total, thresholds);
                }
            }
        }
        recompute_stock_alert_counts(&mut self.data);
        self.feedback_banner = None;
        cx.notify();

        if let Some(handler) = self.on_adjust.clone() {
            handler(
                QuickAdjustRequest {
                    item_id,
                    location_id,
                    qty_delta,
                },
                window,
                cx,
            );
        }
        true
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(hid) = &self.on_hid_key
            && let Some(scanned) = hid(event)
        {
            self.filters.search_query = scanned;
            self.feedback_banner = None;
            cx.notify();
            return;
        }

        if (event.keystroke.modifiers.control
            || event.keystroke.modifiers.alt
            || event.keystroke.modifiers.platform)
            && !event.prefer_character_input
        {
            return;
        }

        if event.keystroke.key.eq_ignore_ascii_case("backspace") {
            if self.filters.search_query.pop().is_some() {
                cx.notify();
            }
            return;
        }

        if event.keystroke.key.eq_ignore_ascii_case("escape") {
            self.filters.search_query.clear();
            self.feedback_banner = None;
            cx.notify();
            return;
        }

        if let Some(text) = event.keystroke.key_char.as_deref() {
            let mut chars = text.chars();
            if let (Some(ch), None) = (chars.next(), chars.next())
                && !ch.is_control()
            {
                self.filters.search_query.push(ch);
                cx.notify();
            }
        }
    }

    fn render_header(&self) -> impl IntoElement {
        let p = self.palette;
        let ws_title = if self.data.workspace_name.trim().is_empty() {
            "Tablero de Estado Diario".to_string()
        } else {
            format!("Tablero de Estado Diario — {}", self.data.workspace_name)
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(p.text_primary)
                            .child(ws_title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child("Operación local-first · ajusta existencias con -1 / +1 o lector HID"),
                    ),
            )
    }

    fn render_alert_band(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let alerts = self.data.alerts;
        let (expiring_bg, expiring_fg) = if alerts.expiring_30d > 0 {
            (p.warning_bg, p.warning_fg)
        } else {
            (p.elevated_bg, p.text_primary)
        };

        let mut band = div()
            .flex()
            .flex_wrap()
            .gap_3()
            .child(self.render_alert_card(
                "alert-out-of-stock",
                "✕",
                "Agotados",
                alerts.out_of_stock,
                AlertFilter::OutOfStock,
                p.critical_bg,
                p.critical_fg,
                cx,
            ))
            .child(self.render_alert_card(
                "alert-low-stock",
                "▲",
                "Bajo mínimo",
                alerts.low_stock,
                AlertFilter::LowStock,
                p.warning_bg,
                p.warning_fg,
                cx,
            ));

        if alerts.expired > 0 {
            band = band.child(self.render_alert_card(
                "alert-expired",
                "✕",
                "Vencidos",
                alerts.expired,
                AlertFilter::Expired,
                p.critical_bg,
                p.critical_fg,
                cx,
            ));
        }

        band = band.child(self.render_alert_card(
            "alert-expiring-30d",
            "◷",
            "Por vencer 30d",
            alerts.expiring_30d,
            AlertFilter::Expiring30d,
            expiring_bg,
            expiring_fg,
            cx,
        ));

        // Silent sync policy: surface «Por revisar» only when conflicts or rejections exist.
        if alerts.pending_review > 0 {
            band = band.child(self.render_alert_card(
                "alert-pending-review",
                "!",
                "Por revisar",
                alerts.pending_review,
                AlertFilter::PendingReview,
                p.critical_bg,
                p.critical_fg,
                cx,
            ));
        }

        band
    }

    #[allow(clippy::too_many_arguments)]
    fn render_alert_card(
        &self,
        id: &'static str,
        icon: &'static str,
        label: &'static str,
        count: usize,
        filter: AlertFilter,
        bg: gpui::Rgba,
        fg: gpui::Rgba,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = self.palette;
        let active = self.filters.alert_filter == filter;
        let border = if active { p.border_active } else { p.border_subtle };
        let label_text = if active {
            format!("● {label}")
        } else {
            label.to_string()
        };

        div()
            .id(id)
            .debug_selector(move || id.to_string())
            .min_w(px(155.0))
            .min_h(px(QUICK_ACTION_MIN_PX))
            .px_3()
            .py_2()
            .rounded_md()
            .border_2()
            .border_color(border)
            .bg(bg)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_alert_filter(filter, cx);
            }))
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_sm()
                    .text_color(fg)
                    .child(icon)
                    .child(label_text),
            )
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::BOLD)
                    .font_features(tabular_nums())
                    .text_color(fg)
                    .child(count.to_string()),
            )
    }

    fn render_filter_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let search_text = if self.filters.search_query.is_empty() {
            "Buscar por nombre, SKU, código o ubicación (teclea o escanea)...".to_string()
        } else {
            self.filters.search_query.clone()
        };
        let search_color = if self.filters.search_query.is_empty() {
            p.text_muted
        } else {
            p.text_primary
        };

        let mut kind_row = div().flex().flex_wrap().items_center().gap_2();
        let kinds = [
            ("kind-all", "Todos", None),
            ("kind-consumable", "Consumibles", Some(ItemKind::Consumable)),
            (
                "kind-expirable",
                "Caducables",
                Some(ItemKind::ExpirableConsumable),
            ),
            ("kind-asset", "Activos", Some(ItemKind::ReusableAsset)),
        ];
        for (id, label, kind) in kinds {
            let active = self.filters.item_kind == kind;
            kind_row = kind_row.child(self.render_filter_chip(
                ElementId::Name(id.into()),
                label,
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_item_kind_filter(kind, cx);
                }),
            ));
        }

        let mut loc_row = div().flex().flex_wrap().items_center().gap_2().child(
            self.render_filter_chip(
                ElementId::Name("loc-all".into()),
                "Todas las ubicaciones",
                self.filters.location_id.is_none(),
                cx.listener(|this, _, _, cx| {
                    this.set_location_filter(None, cx);
                }),
            ),
        );
        for loc in &self.data.locations {
            let loc_id = loc.id;
            let active = self.filters.location_id == Some(loc_id);
            loc_row = loc_row.child(self.render_filter_chip(
                ElementId::Name(format!("loc-{loc_id}").into()),
                loc.name.clone(),
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_location_filter(Some(loc_id), cx);
                }),
            ));
        }

        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .min_h(px(44.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .child(div().text_sm().text_color(search_color).child(search_text))
                    .when(!self.filters.search_query.is_empty(), |row| {
                        row.child(
                            div()
                                .id("clear-search")
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_sm()
                                .bg(p.elevated_bg)
                                .text_xs()
                                .text_color(p.text_primary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.set_search_query("", cx);
                                }))
                                .child("Limpiar"),
                        )
                    }),
            )
            .child(kind_row)
            .child(loc_row)
    }

    fn render_filter_chip(
        &self,
        id: ElementId,
        label: impl Into<SharedString>,
        active: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        let p = self.palette;
        let bg = if active { p.accent_bg } else { p.surface_bg };
        let fg = if active { p.accent_fg } else { p.text_muted };
        let border = if active { p.border_active } else { p.border_subtle };
        let label_text = if active {
            format!("✓ {}", label.into())
        } else {
            label.into().to_string()
        };

        div()
            .id(id)
            .min_h(px(QUICK_ACTION_MIN_PX))
            .px_3()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .border_2()
            .border_color(border)
            .bg(bg)
            .text_xs()
            .text_color(fg)
            .cursor_pointer()
            .on_click(on_click)
            .child(label_text)
    }

    fn render_row(&self, row: &DashboardRowViewModel, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let badge = status_badge(row.stock_status);
        let (badge_bg, badge_fg) = match row.stock_status {
            StockStatus::OutOfStock => (p.critical_bg, p.critical_fg),
            StockStatus::LowStock => (p.warning_bg, p.warning_fg),
            StockStatus::Ok => (p.ok_bg, p.ok_fg),
        };

        let sku_text = row.sku.as_deref().unwrap_or("Sin SKU");
        let loc_text = row
            .location_name
            .as_deref()
            .unwrap_or("Sin ubicación asignada");
        let expiry_tag = if row.has_expired_batch {
            Some(("✕ Lote vencido", p.critical_bg, p.critical_fg))
        } else if row.has_expiring_30d_batch {
            Some(("◷ Vence ≤30d", p.warning_bg, p.warning_fg))
        } else {
            None
        };

        let item_id = row.item_id;
        let location_id = row.location_id;
        let unit = unit_label_es(row.base_unit, row.folded_qty);
        let row_key = match location_id {
            Some(loc) => format!("row-{item_id}-{loc}"),
            None => format!("row-{item_id}-none"),
        };

        let minus_id = format!("{row_key}-minus");
        let plus_id = format!("{row_key}-plus");
        let minus_selector = minus_id.clone();
        let plus_selector = plus_id.clone();

        div()
            .id(ElementId::Name(row_key.clone().into()))
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(p.border_subtle)
            .bg(p.surface_bg)
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            // Left: Identity, location, and text+icon traffic-light status (Serial Position + Von Restorff).
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_w(px(280.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(p.text_primary)
                                    .child(row.name.clone()),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(badge_bg)
                                    .text_xs()
                                    .text_color(badge_fg)
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(badge.icon)
                                    .child(badge.label),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_xs()
                            .text_color(p.text_muted)
                            .child(format!("{sku_text} · {loc_text} · {}", row.category))
                            .when_some(expiry_tag, |meta, (tag, tag_bg, tag_fg)| {
                                meta.child(
                                    div()
                                        .px_1p5()
                                        .rounded_sm()
                                        .bg(tag_bg)
                                        .text_color(tag_fg)
                                        .child(tag),
                                )
                            }),
                    ),
            )
            // Center-right: Folded quantity and min/par thresholds with tabular-nums.
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .font_features(tabular_nums())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(p.text_primary)
                                    .child(format!("{} {unit}", row.folded_qty)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(p.text_muted)
                                    .child(if row.item_total_folded_qty != row.folded_qty {
                                        format!(
                                            "Total {} · Mín {} · Par {}",
                                            row.item_total_folded_qty,
                                            row.min_stock,
                                            row.par_level
                                        )
                                    } else {
                                        format!("Mín {} · Par {}", row.min_stock, row.par_level)
                                    }),
                            ),
                    )
                    // Far right: Ergonomic >= 36px -1 / +1 controls (Fitts's Law).
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id(ElementId::Name(minus_id.into()))
                                    .debug_selector(move || minus_selector.clone())
                                    .min_w(px(QUICK_ACTION_MIN_PX))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(p.border_subtle)
                                    .bg(p.elevated_bg)
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(p.text_primary)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.trigger_quick_adjust(
                                            item_id,
                                            location_id,
                                            -1,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("-1"),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(plus_id.into()))
                                    .debug_selector(move || plus_selector.clone())
                                    .min_w(px(QUICK_ACTION_MIN_PX))
                                    .min_h(px(QUICK_ACTION_MIN_PX))
                                    .px_2()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(p.border_active)
                                    .bg(p.accent_bg)
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(p.accent_fg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.trigger_quick_adjust(
                                            item_id,
                                            location_id,
                                            1,
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child("+1"),
                            ),
                    ),
            )
    }
}

impl Focusable for DailyDashboardView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for DailyDashboardView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette;
        let filtered = self.filtered_rows();
        let review_notice = (self.filters.alert_filter == AlertFilter::PendingReview
            && self.data.alerts.pending_review > 0)
            .then(|| {
                self.data.pending_review_summary.clone().unwrap_or_else(|| {
                    format!(
                        "Por revisar: {} operación(es) con conflicto o rechazo esperan conciliación al sincronizar.",
                        self.data.alerts.pending_review
                    )
                })
            });

        let mut list = div()
            .id("dashboard-rows")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();

        if filtered.is_empty() {
            let empty_msg = if self.loading {
                "Cargando inventario local…"
            } else if self.fatal_error.is_some() {
                "No se pudo cargar la base de datos local."
            } else if self.filters.alert_filter == AlertFilter::PendingReview {
                "No hay artículos directamente ligados en «Por revisar»; revisa el aviso superior."
            } else {
                "No hay artículos que coincidan con los filtros activos."
            };
            list = list.child(
                div()
                    .p_4()
                    .rounded_md()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .text_sm()
                    .text_color(p.text_muted)
                    .child(empty_msg),
            );
        } else {
            for row in filtered {
                list = list.child(self.render_row(row, cx));
            }
        }

        div()
            .id("daily-dashboard-root")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(p.app_bg)
            .text_color(p.text_primary)
            .child(self.render_header())
            .child(self.render_alert_band(cx))
            .child(self.render_filter_bar(cx))
            .when_some(self.fatal_error.clone(), |root, msg| {
                root.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.banner_border)
                        .bg(p.banner_bg)
                        .font_features(tabular_nums())
                        .text_sm()
                        .text_color(p.critical_fg)
                        .child(format!("✕ {msg}")),
                )
            })
            .when_some(review_notice, |root, notice| {
                root.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.warning_fg)
                        .bg(p.warning_bg)
                        .font_features(tabular_nums())
                        .text_sm()
                        .text_color(p.warning_fg)
                        .child(format!("▲ {notice}")),
                )
            })
            .when_some(self.feedback_banner.clone(), |root, msg| {
                root.child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .border_1()
                        .border_color(p.banner_border)
                        .bg(p.banner_bg)
                        .font_features(tabular_nums())
                        .text_sm()
                        .text_color(p.critical_fg)
                        .child(format!("✕ {msg}")),
                )
            })
            .child(list)
    }
}

fn recompute_stock_alert_counts(data: &mut DashboardData) {
    let mut seen_items: HashMap<Uuid, StockStatus> = HashMap::new();
    for row in &data.rows {
        seen_items.entry(row.item_id).or_insert(row.stock_status);
    }

    let mut out_of_stock = 0usize;
    let mut low_stock = 0usize;
    for status in seen_items.values() {
        match status {
            StockStatus::OutOfStock => out_of_stock += 1,
            StockStatus::LowStock => low_stock += 1,
            StockStatus::Ok => {}
        }
    }
    data.alerts.out_of_stock = out_of_stock;
    data.alerts.low_stock = low_stock;
}
