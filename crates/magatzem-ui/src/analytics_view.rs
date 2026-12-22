use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::WorkspacePermissions;
use uuid::Uuid;

use crate::components::{
    BannerTone, ButtonSize, ButtonVariant, PageSizeChangeHandler, PaginationState, StatusTone,
    TableAlign, TableColumn, ToastSink, ToastTone, emit_toast_deferred, infer_toast_tone,
    normalize_feedback_message, render_banner, render_button, render_empty_state,
    render_feedback_banner, render_kpi_tile, render_page_header, render_section_panel_flush,
    render_segmented_tab, render_status_badge, render_table_columns_header,
    render_table_pagination, render_table_scroll_wrap, render_tech_tag, table_min_width_px,
};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, active_palette, tabular_nums};

/// Starter catalog template profiles aligned with `StarterTemplateProfile` (`contracts/api-v1/schemas.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StarterTemplateProfileVm {
    General,
    HardwareStore,
    Grocery,
    Pharmacy,
    SpareParts,
}

impl StarterTemplateProfileVm {
    pub const ALL: [Self; 5] = [
        Self::General,
        Self::HardwareStore,
        Self::Grocery,
        Self::Pharmacy,
        Self::SpareParts,
    ];

    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::HardwareStore => "hardware_store",
            Self::Grocery => "grocery",
            Self::Pharmacy => "pharmacy",
            Self::SpareParts => "spare_parts",
        }
    }

    #[must_use]
    pub const fn label_es(self) -> &'static str {
        match self {
            Self::General => "Almacén general",
            Self::HardwareStore => "Ferretería y herramientas",
            Self::Grocery => "Abarrotes y alimentación",
            Self::Pharmacy => "Farmacia y laboratorio",
            Self::SpareParts => "Repuestos y mantenimiento",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeeklyKpisVm {
    pub currency: String,
    pub days_of_inventory_on_hand: Option<String>,
    pub category_a_stockout_pct: String,
    pub dead_stock_count: u32,
    pub dead_stock_value: String,
    pub gmroi: Option<String>,
    pub cost_coverage_pct: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbcSkuRowVm {
    pub item_id: Uuid,
    pub name: String,
    pub sku: Option<String>,
    pub category: String,
    pub class: String,
    pub total_outflow_qty: u64,
    pub consumption_value: String,
    pub value_share_pct: String,
    pub cumulative_share_pct: String,
    pub current_qty: u64,
    pub min_stock: u32,
    pub is_stockout_or_low_stock: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AbcClassificationVm {
    pub window_days: u32,
    pub currency: String,
    pub total_consumption_value: String,
    pub total_skus: u32,
    pub class_a_count: u32,
    pub class_b_count: u32,
    pub class_c_count: u32,
    pub items: Vec<AbcSkuRowVm>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplenishmentRecommendationVm {
    pub item_id: Uuid,
    pub name: String,
    pub sku: Option<String>,
    pub category: String,
    pub daily_consumption: String,
    pub lead_time_days: u32,
    pub safety_stock_days: u32,
    pub current_min_stock: u32,
    pub recommended_min_stock: u32,
    pub current_par_level: u32,
    pub current_qty: u32,
    pub recommended_order_qty: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnalyticsData {
    pub permissions: WorkspacePermissions,
    pub is_online: bool,
    pub loading: bool,
    pub window_days: u32,
    pub kpis: Option<WeeklyKpisVm>,
    pub abc: Option<AbcClassificationVm>,
    pub recommendations: Vec<ReplenishmentRecommendationVm>,
    pub error_banner: Option<String>,
}

impl Default for AnalyticsData {
    fn default() -> Self {
        Self {
            permissions: WorkspacePermissions::none(),
            is_online: false,
            loading: false,
            window_days: 90,
            kpis: None,
            abc: None,
            recommendations: Vec::new(),
            error_banner: None,
        }
    }
}

pub type RefreshAnalyticsHandler = Arc<dyn Fn(u32, &mut Window, &mut App) + Send + Sync>;
pub type ApplyStarterTemplateHandler =
    Arc<dyn Fn(StarterTemplateProfileVm, &mut Window, &mut App) + Send + Sync>;

/// Returns `true` when reported `costCoveragePct` parses as strictly below 100%.
#[must_use]
pub fn cost_coverage_below_100(raw: &str) -> bool {
    raw.trim()
        .parse::<f64>()
        .is_ok_and(|pct| pct.is_finite() && pct < 100.0)
}

/// Executive Analytics (4 KPIs, Pareto ABC 80/15/5, ROP/EOQ).
pub struct AnalyticsView {
    focus_handle: FocusHandle,
    data: AnalyticsData,
    abc_pagination: PaginationState,
    rop_pagination: PaginationState,
    page_size: usize,
    feedback: Option<SharedString>,
    on_toast: Option<ToastSink>,
    on_refresh: Option<RefreshAnalyticsHandler>,
    on_page_size_change: Option<PageSizeChangeHandler>,
}

impl AnalyticsView {
    pub fn new(data: AnalyticsData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            data,
            abc_pagination: PaginationState::default(),
            rop_pagination: PaginationState::default(),
            page_size: PaginationState::default().page_size,
            feedback: None,
            on_toast: None,
            on_refresh: None,
            on_page_size_change: None,
        }
    }

    #[must_use]
    pub fn with_toast_sink(mut self, sink: ToastSink) -> Self {
        self.on_toast = Some(sink);
        self
    }

    #[must_use]
    pub fn with_on_refresh(mut self, handler: RefreshAnalyticsHandler) -> Self {
        self.on_refresh = Some(handler);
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
        self.abc_pagination.set_page_size(size);
        self.rop_pagination.set_page_size(size);
        cx.notify();
    }

    #[must_use]
    pub fn data(&self) -> &AnalyticsData {
        &self.data
    }

    #[must_use]
    pub fn feedback(&self) -> Option<&SharedString> {
        self.feedback.as_ref()
    }

    pub fn set_shell_context(
        &mut self,
        permissions: WorkspacePermissions,
        is_online: bool,
        cx: &mut Context<Self>,
    ) {
        self.data.permissions = permissions;
        self.data.is_online = is_online;
        if !permissions.can_read_analytics() {
            self.data.kpis = None;
            self.data.abc = None;
            self.data.recommendations.clear();
            self.data.error_banner = None;
            self.data.loading = false;
        }
        cx.notify();
    }

    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.data.loading = loading;
        cx.notify();
    }

    pub fn set_online_analytics(
        &mut self,
        kpis: WeeklyKpisVm,
        abc: AbcClassificationVm,
        recommendations: Vec<ReplenishmentRecommendationVm>,
        cx: &mut Context<Self>,
    ) {
        self.data.loading = false;
        self.data.error_banner = None;
        self.data.window_days = abc.window_days;
        self.data.kpis = Some(kpis);
        self.data.abc = Some(abc);
        self.data.recommendations = recommendations;
        self.abc_pagination.page = 1;
        self.rop_pagination.page = 1;
        cx.notify();
    }

    pub fn set_analytics_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.data.loading = false;
        let normalized = error.and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        self.data.error_banner = normalized.clone();
        if let Some(err) = normalized {
            emit_toast_deferred(self.on_toast.as_ref(), ToastTone::Error, &err, cx);
        }
        cx.notify();
    }

    pub fn set_feedback(&mut self, feedback: Option<SharedString>, cx: &mut Context<Self>) {
        let normalized = normalize_feedback_message(feedback);
        self.feedback = normalized.clone();
        if let Some(msg) = normalized {
            emit_toast_deferred(
                self.on_toast.as_ref(),
                infer_toast_tone(msg.as_ref()),
                msg.as_ref(),
                cx,
            );
        }
        cx.notify();
    }

    pub fn replace_data(&mut self, data: AnalyticsData, cx: &mut Context<Self>) {
        self.data = data;
        self.abc_pagination.page = 1;
        self.rop_pagination.page = 1;
        cx.notify();
    }

    pub fn trigger_refresh(&mut self, window_days: u32, window: &mut Window, cx: &mut Context<Self>) {
        if !self.data.permissions.can_read_analytics() {
            self.set_feedback(
                Some("Sin permiso analytics_read para consultar analítica.".into()),
                cx,
            );
            return;
        }
        if !self.data.is_online {
            self.set_feedback(
                Some("Sin conexión: la analítica requiere conexión con el servidor.".into()),
                cx,
            );
            return;
        }
        self.data.window_days = if window_days == 180 { 180 } else { 90 };
        self.data.loading = true;
        self.data.error_banner = None;
        if let Some(cb) = &self.on_refresh {
            cb(self.data.window_days, window, cx);
        }
        cx.notify();
    }
}

impl Focusable for AnalyticsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AnalyticsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        let can_analytics = self.data.permissions.can_read_analytics();
        let is_online = self.data.is_online;
        let window_days = self.data.window_days;

        let header_actions = can_analytics.then(|| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(render_segmented_tab(
                    p,
                    "analytics-window-90",
                    Some("analytics-window-90".to_string()),
                    "90 d",
                    None,
                    window_days == 90,
                    cx.listener(|this, _, window, cx| {
                        this.trigger_refresh(90, window, cx);
                    }),
                ))
                .child(render_segmented_tab(
                    p,
                    "analytics-window-180",
                    Some("analytics-window-180".to_string()),
                    "180 d",
                    None,
                    window_days == 180,
                    cx.listener(|this, _, window, cx| {
                        this.trigger_refresh(180, window, cx);
                    }),
                ))
                .child(render_button(
                    p,
                    "analytics-refresh-btn",
                    Some("analytics-refresh-btn".to_string()),
                    if self.data.loading {
                        "Cargando…"
                    } else {
                        "Actualizar analítica"
                    },
                    Some(IconName::ArrowsClockwise),
                    if is_online {
                        ButtonVariant::Primary
                    } else {
                        ButtonVariant::Secondary
                    },
                    ButtonSize::Sm,
                    self.data.loading || !is_online,
                    cx.listener(move |this, _, window, cx| {
                        this.trigger_refresh(window_days, window, cx);
                    }),
                ))
                .into_any_element()
        });

        let analytics_section = if !can_analytics {
            render_banner(
                p,
                Some("analytics-access-denied".to_string()),
                BannerTone::Critical,
                IconName::ShieldWarning,
                "Acceso restringido: necesitas permiso analytics_read para consultar los 4 KPIs ejecutivos, ABC y ROP/EOQ.",
            )
            .id(ElementId::Name("analytics-access-denied".into()))
            .into_any_element()
        } else {
            let mut panel = div().flex_shrink_0().flex().flex_col().gap_3();

            if !is_online {
                panel = panel.child(
                    render_banner(
                        p,
                        Some("analytics-offline-notice".to_string()),
                        BannerTone::Warning,
                        IconName::WifiSlash,
                        "Sin conexión: las métricas analíticas (KPIs, ABC, ROP/EOQ) requieren conexión con el servidor.",
                    )
                    .id(ElementId::Name("analytics-offline-notice".into())),
                );
            }

            if self.on_toast.is_none()
                && let Some(err) = &self.data.error_banner
            {
                panel = panel.child(
                    render_banner(
                        p,
                        Some("analytics-error-banner".to_string()),
                        BannerTone::Critical,
                        IconName::XCircle,
                        err.clone(),
                    )
                    .id(ElementId::Name("analytics-error-banner".into())),
                );
            }

            if let Some(kpis) = &self.data.kpis {
                if cost_coverage_below_100(&kpis.cost_coverage_pct) {
                    let is_zero = kpis
                        .cost_coverage_pct
                        .trim()
                        .parse::<f64>()
                        .is_ok_and(|pct| pct == 0.0);
                    let warning_msg = if is_zero {
                        "Cobertura de costos: 0% — asigna costo unitario a tus artículos en Catálogo para calcular valuaciones y GMROI.".to_string()
                    } else {
                        format!(
                            "Cobertura de costos incompleta (< 100%): {}% — algunas valuaciones/GMROI pueden ser parciales.",
                            kpis.cost_coverage_pct
                        )
                    };
                    panel = panel.child(
                        render_banner(
                            p,
                            Some("analytics-cost-coverage-warning".to_string()),
                            BannerTone::Warning,
                            IconName::Warning,
                            warning_msg,
                        )
                        .id(ElementId::Name("analytics-cost-coverage-warning".into())),
                    );
                }

                panel = panel.child(
                    div()
                        .id(ElementId::Name("analytics-kpis-grid".into()))
                        .flex_shrink_0()
                        .debug_selector(|| "analytics-kpis-grid".to_string())
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .child(render_kpi_tile(
                            p,
                            "kpi-doh",
                            None,
                            "DOH (DÍAS INVENTARIO)",
                            kpis.days_of_inventory_on_hand
                                .as_deref()
                                .unwrap_or("—")
                                .to_string(),
                            Some("Cobertura operativa".into()),
                            IconName::Clock,
                            StatusTone::Neutral,
                            false,
                            None,
                        ))
                        .child(render_kpi_tile(
                            p,
                            "kpi-stockout-a",
                            None,
                            "% STOCKOUT CAT. A",
                            format!("{}%", kpis.category_a_stockout_pct),
                            Some("Artículos críticos clase A".into()),
                            IconName::Warning,
                            StatusTone::Warning,
                            false,
                            None,
                        ))
                        .child(render_kpi_tile(
                            p,
                            "kpi-dead-stock",
                            None,
                            "STOCK MUERTO (> 90 D)",
                            format!("{} uds", kpis.dead_stock_count),
                            Some(format!("Valor {} {}", kpis.dead_stock_value, kpis.currency).into()),
                            IconName::Package,
                            StatusTone::Neutral,
                            false,
                            None,
                        ))
                        .child(render_kpi_tile(
                            p,
                            "kpi-gmroi",
                            None,
                            "GMROI",
                            kpis.gmroi.as_deref().unwrap_or("—").to_string(),
                            Some(format!("Cobertura costo {}%", kpis.cost_coverage_pct).into()),
                            IconName::ChartBar,
                            StatusTone::Neutral,
                            false,
                            None,
                        )),
                );
            } else if is_online {
                panel = panel.child(render_banner(
                    p,
                    None,
                    BannerTone::Info,
                    IconName::Info,
                    "Pulsa «Actualizar analítica» para cargar los 4 KPIs y tablas ABC / ROP desde el servidor.",
                ));
            }

            if let Some(abc) = &self.data.abc {
                let abc_cols = [
                    TableColumn::fixed("CLASE", 64.0, TableAlign::Left),
                    TableColumn::flex("ARTÍCULO", 164.0, TableAlign::Left),
                    TableColumn::fixed("CATEGORÍA", 108.0, TableAlign::Left),
                    TableColumn::fixed("SALIDAS", 76.0, TableAlign::Right),
                    TableColumn::fixed("VALOR", 96.0, TableAlign::Right),
                    TableColumn::fixed("SHARE / ACUM.", 120.0, TableAlign::Right),
                    TableColumn::fixed("ESTADO", 152.0, TableAlign::Right),
                ];
                let mut abc_table = div()
                    .id("analytics-abc-table")
                    .flex()
                    .flex_col()
                    .child(render_table_columns_header(p, &abc_cols));
                let total = abc.items.len();
                if total == 0 {
                    abc_table = abc_table.child(
                        div()
                            .id("analytics-abc-empty")
                            .debug_selector(|| "analytics-abc-empty".to_string())
                            .child(render_empty_state(
                                p,
                                IconName::ChartBar,
                                "Sin consumos registrados en esta ventana",
                                Some(
                                    "Cuando existan salidas de inventario, aquí verás la clasificación Pareto ABC."
                                        .into(),
                                ),
                            )),
                    );
                } else {
                    let range = self.abc_pagination.slice_range(total);
                    let slice_end = range.end;
                    for idx in range {
                        let item = &abc.items[idx];
                        let (st_tone, st_icon, st_label) = if item.is_stockout_or_low_stock {
                            (StatusTone::Warning, IconName::Warning, "Bajo / Stockout")
                        } else {
                            (StatusTone::Ok, IconName::CheckCircle, "Saludable")
                        };
                        abc_table = abc_table.child(
                            div()
                                .id(ElementId::Name(format!("analytics-abc-row-{idx}").into()))
                                .px_3()
                                .py_2()
                                .when(idx + 1 < slice_end, |r| {
                                    r.border_b_1().border_color(p.border_subtle)
                                })
                                .hover(move |s| s.bg(p.elevated_bg))
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .w(px(64.0))
                                        .flex_shrink_0()
                                        .child(render_tech_tag(p, item.class.clone())),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(164.0))
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_BODY))
                                        .line_height(px(24.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child(item.name.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(108.0))
                                        .flex_shrink_0()
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_secondary)
                                        .child(item.category.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(76.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_secondary)
                                        .text_right()
                                        .child(item.total_outflow_qty.to_string()),
                                )
                                .child(
                                    div()
                                        .w(px(96.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_primary)
                                        .text_right()
                                        .child(item.consumption_value.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(120.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_muted)
                                        .text_right()
                                        .child(format!(
                                            "{}% / {}%",
                                            item.value_share_pct, item.cumulative_share_pct
                                        )),
                                )
                                .child(
                                    div()
                                        .w(px(152.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .child(render_status_badge(
                                            p,
                                            st_tone,
                                            st_icon,
                                            format!(
                                                "{st_label} ({}/{})",
                                                item.current_qty, item.min_stock
                                            ),
                                        )),
                                ),
                        );
                    }
                }

                let on_size = self.on_page_size_change.clone();
                let abc_body = div()
                    .flex()
                    .flex_col()
                    .child(render_table_scroll_wrap(
                        "analytics-abc-scroll",
                        table_min_width_px(&abc_cols, 0.0),
                        abc_table.into_any_element(),
                    ))
                    .child(render_table_pagination(
                        p,
                        "analytics-abc-pagination",
                        self.abc_pagination,
                        total,
                        cx.listener(move |this, page, _, cx| {
                            this.abc_pagination.set_page(*page, total);
                            cx.notify();
                        }),
                        cx.listener(move |this, size, window, cx| {
                            this.set_page_size(*size, cx);
                            if let Some(cb) = &on_size {
                                cb(*size, window, cx);
                            }
                        }),
                    ))
                    .into_any_element();

                panel = panel.child(render_section_panel_flush(
                    p,
                    "analytics-abc-card",
                    Some("analytics-abc-card".to_string()),
                    "Clasificación Pareto ABC (80/15/5)",
                    None,
                    Some(
                        render_tech_tag(
                            p,
                            format!(
                                "Ventana {} d · {} {} · A:{} B:{} C:{}",
                                abc.window_days,
                                abc.total_consumption_value,
                                abc.currency,
                                abc.class_a_count,
                                abc.class_b_count,
                                abc.class_c_count
                            ),
                        )
                        .into_any_element(),
                    ),
                    abc_body,
                ));
            }

            if self.data.kpis.is_some() || !self.data.recommendations.is_empty() {
                let rop_cols = [
                    TableColumn::flex("ARTÍCULO", 180.0, TableAlign::Left),
                    TableColumn::fixed("CATEGORÍA", 120.0, TableAlign::Left),
                    TableColumn::fixed("CONSUMO/D", 96.0, TableAlign::Right),
                    TableColumn::fixed("ROP ACT → REC", 116.0, TableAlign::Right),
                    TableColumn::fixed("ACTUAL / PAR", 116.0, TableAlign::Right),
                    TableColumn::fixed("PEDIDO SUGERIDO", 132.0, TableAlign::Right),
                ];
                let mut rop_table = div()
                    .id("analytics-rop-table")
                    .flex()
                    .flex_col()
                    .child(render_table_columns_header(p, &rop_cols));
                let total = self.data.recommendations.len();
                if total == 0 {
                    rop_table = rop_table.child(
                        div()
                            .id("analytics-rop-empty")
                            .debug_selector(|| "analytics-rop-empty".to_string())
                            .child(render_empty_state(
                                p,
                                IconName::Package,
                                "Sin recomendaciones ROP / EOQ por ahora",
                                Some(
                                    "Se necesitan salidas históricas y plazos de entrega para sugerir puntos de reorden."
                                        .into(),
                                ),
                            )),
                    );
                } else {
                    let range = self.rop_pagination.slice_range(total);
                    let slice_end = range.end;
                    for idx in range {
                        let rec = &self.data.recommendations[idx];
                        let order_text = rec
                            .recommended_order_qty
                            .map_or_else(|| "N/D".to_string(), |q| format!("{q} uds"));
                        rop_table = rop_table.child(
                            div()
                                .id(ElementId::Name(format!("analytics-rop-row-{idx}").into()))
                                .px_3()
                                .py_2()
                                .when(idx + 1 < slice_end, |r| {
                                    r.border_b_1().border_color(p.border_subtle)
                                })
                                .hover(move |s| s.bg(p.elevated_bg))
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(180.0))
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_BODY))
                                        .line_height(px(24.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(p.text_primary)
                                        .child(rec.name.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(120.0))
                                        .flex_shrink_0()
                                        .truncate()
                                        .font_family(FONT_UI)
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_secondary)
                                        .child(rec.category.clone()),
                                )
                                .child(
                                    div()
                                        .w(px(96.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_secondary)
                                        .text_right()
                                        .child(format!("{}/d", rec.daily_consumption)),
                                )
                                .child(
                                    div()
                                        .w(px(116.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_primary)
                                        .text_right()
                                        .child(format!(
                                            "{} → {}",
                                            rec.current_min_stock, rec.recommended_min_stock
                                        )),
                                )
                                .child(
                                    div()
                                        .w(px(116.0))
                                        .flex_shrink_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(20.0))
                                        .text_color(p.text_muted)
                                        .text_right()
                                        .child(format!("{} / {}", rec.current_qty, rec.current_par_level)),
                                )
                                .child(
                                    div()
                                        .w(px(132.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .justify_end()
                                        .child(render_tech_tag(p, order_text)),
                                ),
                        );
                    }
                }
                let on_size = self.on_page_size_change.clone();
                let rop_body = div()
                    .flex()
                    .flex_col()
                    .child(render_table_scroll_wrap(
                        "analytics-rop-scroll",
                        table_min_width_px(&rop_cols, 0.0),
                        rop_table.into_any_element(),
                    ))
                    .child(render_table_pagination(
                        p,
                        "analytics-rop-pagination",
                        self.rop_pagination,
                        total,
                        cx.listener(move |this, page, _, cx| {
                            this.rop_pagination.set_page(*page, total);
                            cx.notify();
                        }),
                        cx.listener(move |this, size, window, cx| {
                            this.set_page_size(*size, cx);
                            if let Some(cb) = &on_size {
                                cb(*size, window, cx);
                            }
                        }),
                    ))
                    .into_any_element();
                panel = panel.child(render_section_panel_flush(
                    p,
                    "analytics-rop-card",
                    Some("analytics-rop-card".to_string()),
                    "Recomendaciones ROP / EOQ",
                    None,
                    None,
                    rop_body,
                ));
            }

            panel.into_any_element()
        };

        div()
            .id(ElementId::Name("analytics-view-root".into()))
            .track_focus(&self.focus_handle)
            .size_full()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .bg(p.app_bg)
            .font_family(FONT_UI)
            .child(render_page_header(
                p,
                "Analítica ejecutiva",
                Some("KPIs semanales, Pareto ABC 80/15/5 y ROP/EOQ (solo lectura con conexión).".into()),
                header_actions,
            ))
            .when(self.on_toast.is_none(), |root| {
                root.when_some(self.feedback.clone(), |root2, msg| {
                    root2.child(
                        render_feedback_banner(p, None, msg)
                            .id(ElementId::Name("analytics-feedback".into())),
                    )
                })
            })
            .child(analytics_section)
    }
}
