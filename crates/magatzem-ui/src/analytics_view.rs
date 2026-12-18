use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Context, ElementId, FocusHandle, Focusable, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::WorkspacePermissions;
use uuid::Uuid;

use crate::theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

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

/// Executive Analytics (4 KPIs, Pareto ABC 80/15/5, ROP/EOQ) + offline Starter Templates.
pub struct AnalyticsView {
    focus_handle: FocusHandle,
    data: AnalyticsData,
    feedback: Option<SharedString>,
    on_refresh: Option<RefreshAnalyticsHandler>,
    on_apply_template: Option<ApplyStarterTemplateHandler>,
}

impl AnalyticsView {
    pub fn new(data: AnalyticsData, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            data,
            feedback: None,
            on_refresh: None,
            on_apply_template: None,
        }
    }

    #[must_use]
    pub fn with_on_refresh(mut self, handler: RefreshAnalyticsHandler) -> Self {
        self.on_refresh = Some(handler);
        self
    }

    #[must_use]
    pub fn with_on_apply_template(mut self, handler: ApplyStarterTemplateHandler) -> Self {
        self.on_apply_template = Some(handler);
        self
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
        cx.notify();
    }

    pub fn set_analytics_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.data.loading = false;
        self.data.error_banner = error;
        cx.notify();
    }

    pub fn set_feedback(&mut self, feedback: Option<SharedString>, cx: &mut Context<Self>) {
        self.feedback = feedback;
        cx.notify();
    }

    pub fn replace_data(&mut self, data: AnalyticsData, cx: &mut Context<Self>) {
        self.data = data;
        cx.notify();
    }

    pub fn trigger_refresh(&mut self, window_days: u32, window: &mut Window, cx: &mut Context<Self>) {
        if !self.data.permissions.can_read_analytics() {
            self.feedback =
                Some("Sin permiso analytics_read para consultar analítica.".into());
            cx.notify();
            return;
        }
        if !self.data.is_online {
            self.feedback =
                Some("Sin conexión: la analítica requiere conexión con el servidor.".into());
            cx.notify();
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

    pub fn trigger_apply_template(
        &mut self,
        profile: StarterTemplateProfileVm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.data.permissions.can_manage() {
            self.feedback = Some(
                "Requiere permiso inventory_manage para aplicar plantillas iniciales.".into(),
            );
            cx.notify();
            return;
        }
        if let Some(cb) = &self.on_apply_template {
            cb(profile, window, cx);
        }
    }

    fn render_kpi_card(
        palette: WarehousePalette,
        id: &'static str,
        label: &'static str,
        value: String,
        sublabel: String,
    ) -> gpui::Stateful<gpui::Div> {
        div()
            .id(ElementId::Name(id.into()))
            .flex_1()
            .min_w(px(170.0))
            .p_3()
            .rounded_md()
            .bg(palette.surface_bg)
            .border_1()
            .border_color(palette.border_subtle)
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(palette.text_muted).child(label))
            .child(
                div()
                    .text_xl()
                    .font_features(tabular_nums())
                    .text_color(palette.text_primary)
                    .child(value),
            )
            .child(
                div()
                    .text_xs()
                    .font_features(tabular_nums())
                    .text_color(palette.text_muted)
                    .child(sublabel),
            )
    }
}

impl Focusable for AnalyticsView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AnalyticsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = WarehousePalette::dark();
        let can_analytics = self.data.permissions.can_read_analytics();
        let can_manage = self.data.permissions.can_manage();
        let is_online = self.data.is_online;
        let window_days = self.data.window_days;

        let header = div()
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
                            .text_lg()
                            .text_color(palette.text_primary)
                            .child("Analítica ejecutiva y plantillas iniciales"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.text_muted)
                            .child("KPIs semanales, Pareto ABC 80/15/5, ROP/EOQ (solo lectura online) y plantillas offline"),
                    ),
            )
            .when(can_analytics, |row| {
                row.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id(ElementId::Name("analytics-window-90".into()))
                                .debug_selector(|| "analytics-window-90".to_string())
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .flex()
                                .items_center()
                                .rounded_md()
                                .border_1()
                                .border_color(if window_days == 90 {
                                    palette.border_active
                                } else {
                                    palette.border_subtle
                                })
                                .bg(if window_days == 90 {
                                    palette.accent_bg
                                } else {
                                    palette.elevated_bg
                                })
                                .text_xs()
                                .text_color(if window_days == 90 {
                                    palette.accent_fg
                                } else {
                                    palette.text_primary
                                })
                                .font_features(tabular_nums())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.trigger_refresh(90, window, cx);
                                }))
                                .child("90 d"),
                        )
                        .child(
                            div()
                                .id(ElementId::Name("analytics-window-180".into()))
                                .debug_selector(|| "analytics-window-180".to_string())
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .flex()
                                .items_center()
                                .rounded_md()
                                .border_1()
                                .border_color(if window_days == 180 {
                                    palette.border_active
                                } else {
                                    palette.border_subtle
                                })
                                .bg(if window_days == 180 {
                                    palette.accent_bg
                                } else {
                                    palette.elevated_bg
                                })
                                .text_xs()
                                .text_color(if window_days == 180 {
                                    palette.accent_fg
                                } else {
                                    palette.text_primary
                                })
                                .font_features(tabular_nums())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.trigger_refresh(180, window, cx);
                                }))
                                .child("180 d"),
                        )
                        .child(
                            div()
                                .id(ElementId::Name("analytics-refresh-btn".into()))
                                .debug_selector(|| "analytics-refresh-btn".to_string())
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .flex()
                                .items_center()
                                .rounded_md()
                                .border_1()
                                .border_color(palette.border_subtle)
                                .bg(if is_online {
                                    palette.accent_bg
                                } else {
                                    palette.surface_bg
                                })
                                .text_xs()
                                .text_color(if is_online {
                                    palette.accent_fg
                                } else {
                                    palette.text_muted
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.trigger_refresh(window_days, window, cx);
                                }))
                                .child(if self.data.loading {
                                    "↻ Cargando…"
                                } else {
                                    "↻ Actualizar analítica"
                                }),
                        ),
                )
            });

        let analytics_section = if !can_analytics {
            div()
                .id(ElementId::Name("analytics-access-denied".into()))
                .debug_selector(|| "analytics-access-denied".to_string())
                .p_4()
                .rounded_md()
                .bg(palette.banner_bg)
                .border_1()
                .border_color(palette.banner_border)
                .text_sm()
                .text_color(palette.critical_fg)
                .child("🔒 Acceso restringido: necesitas permiso analytics_read para consultar los 4 KPIs ejecutivos, ABC y ROP/EOQ.")
                .into_any_element()
        } else {
            let mut panel = div().flex().flex_col().gap_3();

            if !is_online {
                panel = panel.child(
                    div()
                        .id(ElementId::Name("analytics-offline-notice".into()))
                        .debug_selector(|| "analytics-offline-notice".to_string())
                        .p_3()
                        .rounded_md()
                        .bg(palette.warning_bg)
                        .border_1()
                        .border_color(palette.warning_fg)
                        .text_sm()
                        .text_color(palette.warning_fg)
                        .child("▲ Sin conexión: las métricas analíticas (KPIs, ABC, ROP/EOQ) requieren conexión con el servidor."),
                );
            }

            if let Some(err) = &self.data.error_banner {
                panel = panel.child(
                    div()
                        .id(ElementId::Name("analytics-error-banner".into()))
                        .debug_selector(|| "analytics-error-banner".to_string())
                        .p_3()
                        .rounded_md()
                        .bg(palette.banner_bg)
                        .border_1()
                        .border_color(palette.banner_border)
                        .text_sm()
                        .text_color(palette.critical_fg)
                        .child(format!("▲ {err}")),
                );
            }

            if let Some(kpis) = &self.data.kpis {
                if cost_coverage_below_100(&kpis.cost_coverage_pct) {
                    panel = panel.child(
                        div()
                            .id(ElementId::Name("analytics-cost-coverage-warning".into()))
                            .debug_selector(|| "analytics-cost-coverage-warning".to_string())
                            .p_3()
                            .rounded_md()
                            .bg(palette.warning_bg)
                            .border_1()
                            .border_color(palette.warning_fg)
                            .font_features(tabular_nums())
                            .text_sm()
                            .text_color(palette.warning_fg)
                            .child(format!(
                                "▲ Cobertura de costos incompleta (< 100%): {}% — algunas valuaciones/GMROI pueden ser parciales.",
                                kpis.cost_coverage_pct
                            )),
                    );
                }

                panel = panel.child(
                    div()
                        .id(ElementId::Name("analytics-kpis-grid".into()))
                        .debug_selector(|| "analytics-kpis-grid".to_string())
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .child(Self::render_kpi_card(
                            palette,
                            "kpi-doh",
                            "DOH (Días de inventario)",
                            kpis.days_of_inventory_on_hand
                                .as_deref()
                                .unwrap_or("—")
                                .to_string(),
                            "Cobertura operativa".to_string(),
                        ))
                        .child(Self::render_kpi_card(
                            palette,
                            "kpi-stockout-a",
                            "% Stockout Cat. A",
                            format!("{}%", kpis.category_a_stockout_pct),
                            "Artículos críticos clase A".to_string(),
                        ))
                        .child(Self::render_kpi_card(
                            palette,
                            "kpi-dead-stock",
                            "Stock muerto (> 90 d)",
                            format!("{} uds", kpis.dead_stock_count),
                            format!("Valor {} {}", kpis.dead_stock_value, kpis.currency),
                        ))
                        .child(Self::render_kpi_card(
                            palette,
                            "kpi-gmroi",
                            "GMROI",
                            kpis.gmroi.as_deref().unwrap_or("—").to_string(),
                            format!("Cobertura costo {}%", kpis.cost_coverage_pct),
                        )),
                );
            } else if is_online {
                panel = panel.child(
                    div()
                        .p_3()
                        .rounded_md()
                        .bg(palette.surface_bg)
                        .border_1()
                        .border_color(palette.border_subtle)
                        .text_sm()
                        .text_color(palette.text_muted)
                        .child("Pulsa «↻ Actualizar analítica» para cargar los 4 KPIs y tablas ABC / ROP desde el servidor."),
                );
            }

            if let Some(abc) = &self.data.abc {
                let mut abc_card = div()
                    .id(ElementId::Name("analytics-abc-card".into()))
                    .debug_selector(|| "analytics-abc-card".to_string())
                    .p_3()
                    .rounded_md()
                    .bg(palette.surface_bg)
                    .border_1()
                    .border_color(palette.border_subtle)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(palette.text_primary)
                                    .child("Clasificación Pareto ABC (80/15/5)"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .font_features(tabular_nums())
                                    .text_color(palette.text_muted)
                                    .child(format!(
                                        "Ventana {} d · Total {} {} · A:{} B:{} C:{}",
                                        abc.window_days,
                                        abc.total_consumption_value,
                                        abc.currency,
                                        abc.class_a_count,
                                        abc.class_b_count,
                                        abc.class_c_count
                                    )),
                            ),
                    );

                for (idx, item) in abc.items.iter().enumerate() {
                    let status_badge = if item.is_stockout_or_low_stock {
                        ("▲", "Bajo / Stockout")
                    } else {
                        ("✓", "Saludable")
                    };
                    abc_card = abc_card.child(
                        div()
                            .id(ElementId::Name(format!("analytics-abc-row-{idx}").into()))
                            .p_2()
                            .rounded_sm()
                            .bg(palette.elevated_bg)
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.text_primary)
                                    .child(format!(
                                        "[{}] {} · {}",
                                        item.class, item.name, item.category
                                    )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .font_features(tabular_nums())
                                    .text_xs()
                                    .child(
                                        div().text_color(palette.text_muted).child(format!(
                                            "Salidas: {} · Valor: {} ({}% / acum {}%)",
                                            item.total_outflow_qty,
                                            item.consumption_value,
                                            item.value_share_pct,
                                            item.cumulative_share_pct
                                        )),
                                    )
                                    .child(
                                        div()
                                            .text_color(if item.is_stockout_or_low_stock {
                                                palette.warning_fg
                                            } else {
                                                palette.ok_fg
                                            })
                                            .child(format!(
                                                "{} {} ({}/{})",
                                                status_badge.0,
                                                status_badge.1,
                                                item.current_qty,
                                                item.min_stock
                                            )),
                                    ),
                            ),
                    );
                }
                panel = panel.child(abc_card);
            }

            if !self.data.recommendations.is_empty() {
                let mut rop_card = div()
                    .id(ElementId::Name("analytics-rop-card".into()))
                    .debug_selector(|| "analytics-rop-card".to_string())
                    .p_3()
                    .rounded_md()
                    .bg(palette.surface_bg)
                    .border_1()
                    .border_color(palette.border_subtle)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .text_color(palette.text_primary)
                            .child("Recomendaciones ROP / EOQ"),
                    );
                for (idx, rec) in self.data.recommendations.iter().enumerate() {
                    let order_text = rec
                        .recommended_order_qty
                        .map_or_else(|| "EOQ N/D".to_string(), |q| format!("Pedir {q}"));
                    rop_card = rop_card.child(
                        div()
                            .id(ElementId::Name(format!("analytics-rop-row-{idx}").into()))
                            .p_2()
                            .rounded_sm()
                            .bg(palette.elevated_bg)
                            .flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(palette.text_primary)
                                    .child(format!("{} · {}", rec.name, rec.category)),
                            )
                            .child(
                                div()
                                    .font_features(tabular_nums())
                                    .text_xs()
                                    .text_color(palette.text_muted)
                                    .child(format!(
                                        "Consumo {}/d · ROP {}→{} · Par {} · Actual {} · {}",
                                        rec.daily_consumption,
                                        rec.current_min_stock,
                                        rec.recommended_min_stock,
                                        rec.current_par_level,
                                        rec.current_qty,
                                        order_text
                                    )),
                            ),
                    );
                }
                panel = panel.child(rop_card);
            }

            panel.into_any_element()
        };

        let templates_section = {
            let mut box_div = div()
                .id(ElementId::Name("analytics-templates-section".into()))
                .p_3()
                .rounded_md()
                .bg(palette.surface_bg)
                .border_1()
                .border_color(palette.border_subtle)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .text_color(palette.text_primary)
                        .child("Plantillas iniciales de catálogo (encolado offline idempotente)"),
                );

            if !can_manage {
                box_div = box_div.child(
                    div()
                        .id(ElementId::Name("analytics-templates-denied".into()))
                        .debug_selector(|| "analytics-templates-denied".to_string())
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child("🔒 Requiere permiso inventory_manage para aplicar una plantilla inicial al almacén."),
                );
            } else {
                let mut row = div().flex().flex_wrap().gap_2();
                for profile in StarterTemplateProfileVm::ALL {
                    let tpl_sel = format!("analytics-template-{}", profile.slug());
                    row = row.child(
                        div()
                            .id(ElementId::Name(tpl_sel.clone().into()))
                            .debug_selector(move || tpl_sel.clone())
                            .min_h(px(QUICK_ACTION_MIN_PX))
                            .px_3()
                            .flex()
                            .items_center()
                            .rounded_md()
                            .bg(palette.elevated_bg)
                            .border_1()
                            .border_color(palette.border_subtle)
                            .text_xs()
                            .text_color(palette.text_primary)
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.trigger_apply_template(profile, window, cx);
                            }))
                            .child(format!("+ {}", profile.label_es())),
                    );
                }
                box_div = box_div.child(row);
            }
            box_div
        };

        div()
            .id(ElementId::Name("analytics-view-root".into()))
            .track_focus(&self.focus_handle)
            .size_full()
            .p_4()
            .flex()
            .flex_col()
            .gap_4()
            .bg(palette.app_bg)
            .child(header)
            .when_some(self.feedback.clone(), |root, msg| {
                root.child(
                    div()
                        .id(ElementId::Name("analytics-feedback".into()))
                        .p_2()
                        .rounded_md()
                        .bg(palette.elevated_bg)
                        .border_1()
                        .border_color(palette.border_active)
                        .text_xs()
                        .text_color(palette.text_primary)
                        .child(msg),
                )
            })
            .child(analytics_section)
            .child(templates_section)
    }
}
