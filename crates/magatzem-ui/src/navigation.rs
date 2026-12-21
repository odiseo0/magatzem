use gpui::prelude::FluentBuilder;
use gpui::{
    Context, ElementId, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{WorkspacePermissions, WorkspaceRole};

use crate::components::{StatusTone, render_count_pill, render_tech_tag};
use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::{IconName, IconWeight, icon, icon_weighted};
use crate::theme::{
    QUICK_ACTION_MIN_PX, SIDEBAR_COLLAPSED_PX, SIDEBAR_EXPANDED_PX, TYPE_BODY, TYPE_CAPTION,
    ThemeMode, WarehousePalette, active_palette,
};

/// Operational navigation groups for the industrial sidebar (`Hick's Law` + `Serial Position`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NavGroup {
    Operacion,
    Logistica,
    Sistema,
}

impl NavGroup {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Operacion => "OPERACIÓN",
            Self::Logistica => "LOGÍSTICA",
            Self::Sistema => "SISTEMA",
        }
    }
}

/// Top-level workspace sections rendered in the persistent desktop sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppSection {
    Dashboard,
    Catalog,
    ItemDetail,
    CycleCount,
    Restock,
    Receiving,
    Incidents,
    Analytics,
    Admin,
    Review,
}

impl AppSection {
    /// Deterministic element ID slug for GPUI visual testing and debug selectors.
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Dashboard => "dashboard",
            Self::Catalog => "catalog",
            Self::ItemDetail => "item-detail",
            Self::CycleCount => "cycle-count",
            Self::Restock => "restock",
            Self::Receiving => "receiving",
            Self::Incidents => "incidents",
            Self::Analytics => "analytics",
            Self::Admin => "admin",
            Self::Review => "review",
        }
    }

    /// Phosphor icon associated with this section (`DESIGN.md`).
    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::Dashboard => IconName::SquaresFour,
            Self::Catalog => IconName::Package,
            Self::ItemDetail => IconName::MagnifyingGlass,
            Self::CycleCount => IconName::ClipboardText,
            Self::Restock => IconName::ArrowsClockwise,
            Self::Receiving => IconName::Truck,
            Self::Incidents => IconName::Warning,
            Self::Analytics => IconName::ChartBar,
            Self::Admin => IconName::SlidersHorizontal,
            Self::Review => IconName::Flag,
        }
    }

    /// Operational sidebar group (`Operación`, `Logística`, `Sistema`).
    #[must_use]
    pub const fn group(self) -> NavGroup {
        match self {
            Self::Dashboard | Self::Catalog | Self::ItemDetail | Self::CycleCount => {
                NavGroup::Operacion
            }
            Self::Restock | Self::Receiving | Self::Incidents => NavGroup::Logistica,
            Self::Analytics | Self::Admin | Self::Review => NavGroup::Sistema,
        }
    }

    /// Human-readable Spanish section label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Dashboard => "Tablero",
            Self::Catalog => "Catálogo",
            Self::ItemDetail => "Ficha",
            Self::CycleCount => "Conteo Rápido",
            Self::Restock => "Reposición",
            Self::Receiving => "Recepción",
            Self::Incidents => "Incidencias",
            Self::Analytics => "Analítica",
            Self::Admin => "Administración",
            Self::Review => "Por revisar",
        }
    }

    /// Legacy tuple accessor preserved for tests/callers (`icon` fallback + explicit label).
    #[must_use]
    pub const fn icon_and_label(self) -> (&'static str, &'static str) {
        let symbol = match self {
            Self::Dashboard => "TAB",
            Self::Catalog => "CAT",
            Self::ItemDetail => "FIC",
            Self::CycleCount => "CNT",
            Self::Restock => "REP",
            Self::Receiving => "REC",
            Self::Incidents => "INC",
            Self::Analytics => "ANA",
            Self::Admin => "ADM",
            Self::Review => "REV",
        };
        (symbol, self.label())
    }

    /// Evaluates whether the current workspace role and RBAC permissions allow accessing this tab.
    ///
    /// Note: `WorkspaceRole::Integration` is **never** treated as `WorkspaceRole::Owner`,
    /// and `Review` appears only when `pending_review_total > 0` (`DESIGN-RULES.md`).
    #[must_use]
    pub const fn is_accessible(
        self,
        role: WorkspaceRole,
        perms: WorkspacePermissions,
        pending_review_total: usize,
    ) -> bool {
        match self {
            Self::Dashboard | Self::Catalog | Self::ItemDetail => perms.can_read(),
            Self::CycleCount | Self::Receiving => perms.can_use(),
            Self::Restock | Self::Incidents => perms.can_read() || perms.can_use(),
            Self::Analytics => perms.can_read_analytics(),
            // Strictly Owner: Member and Integration cannot enter RBAC/Integration token admin.
            Self::Admin => matches!(role, WorkspaceRole::Owner),
            Self::Review => pending_review_total > 0,
        }
    }
}

/// Returns the ordered list of sidebar sections permitted for `role` and `perms`.
#[must_use]
pub fn visible_sections(
    role: WorkspaceRole,
    perms: WorkspacePermissions,
    pending_review_total: usize,
) -> Vec<AppSection> {
    const ALL_TABS: [AppSection; 9] = [
        AppSection::Dashboard,
        AppSection::Catalog,
        AppSection::CycleCount,
        AppSection::Restock,
        AppSection::Receiving,
        AppSection::Incidents,
        AppSection::Analytics,
        AppSection::Admin,
        AppSection::Review,
    ];
    ALL_TABS
        .into_iter()
        .filter(|sec| sec.is_accessible(role, perms, pending_review_total))
        .collect()
}

/// Renders the persistent collapsible Linear/Attio-style industrial sidebar (`224 px` / `60 px`).
#[allow(clippy::too_many_arguments)]
pub fn render_sidebar<V: Render>(
    workspace_name: &str,
    role: WorkspaceRole,
    permissions: WorkspacePermissions,
    active_section: AppSection,
    open_incidents: usize,
    pending_review_total: usize,
    collapsed: bool,
    show_logout: bool,
    cx: &mut Context<V>,
    on_select: impl Fn(&mut V, AppSection, &mut Window, &mut Context<V>) + Clone + 'static,
    on_toggle_theme: impl Fn(&mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    on_toggle_collapse: impl Fn(&mut V, &mut Window, &mut Context<V>) + Clone + 'static,
    on_logout: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> impl IntoElement {
    let p: WarehousePalette = active_palette(cx);
    let sections = visible_sections(role, permissions, pending_review_total);
    let effective_active = match active_section {
        AppSection::ItemDetail => AppSection::Catalog,
        AppSection::Review if pending_review_total == 0 => AppSection::Dashboard,
        other => other,
    };

    let role_badge = match role {
        WorkspaceRole::Owner => "PROPIETARIO",
        WorkspaceRole::Member => "OPERADOR",
        WorkspaceRole::Integration => "INTEGRACIÓN",
    };

    let ws_title = if workspace_name.trim().is_empty() {
        "Magatzem".to_string()
    } else {
        workspace_name.to_string()
    };

    let sidebar_w = if collapsed {
        SIDEBAR_COLLAPSED_PX
    } else {
        SIDEBAR_EXPANDED_PX
    };

    let mut nav_body = div()
        .id("sidebar-nav-body")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .py_3()
        .flex()
        .flex_col()
        .gap_3();

    for group in [NavGroup::Operacion, NavGroup::Logistica, NavGroup::Sistema] {
        let group_items: Vec<AppSection> = sections
            .iter()
            .copied()
            .filter(|s| s.group() == group)
            .collect();
        if group_items.is_empty() {
            continue;
        }

        let mut group_col = div().flex_shrink_0().px_2().flex().flex_col().gap_1();
        if !collapsed {
            group_col = group_col.child(
                div()
                    .px_2()
                    .pb_0p5()
                    .font_family(FONT_UI)
                    .text_size(px(TYPE_CAPTION))
                    .line_height(px(16.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(p.text_muted)
                    .child(group.label()),
            );
        }

        for section in group_items {
            let active = effective_active == section;
            let id = format!("nav-tab-{}", section.slug());
            let selector = id.clone();
            let badge_count = match section {
                AppSection::Incidents if open_incidents > 0 => Some((StatusTone::Warning, open_incidents)),
                AppSection::Review if pending_review_total > 0 => {
                    Some((StatusTone::Critical, pending_review_total))
                }
                _ => None,
            };
            let on_select = on_select.clone();

            let icon_color = if active { p.accent_bg } else { p.text_secondary };
            let icon_weight = if active {
                IconWeight::Bold
            } else {
                IconWeight::Regular
            };

            let item_bg = if active { p.surface_bg } else { p.sidebar_bg };
            let item_border = if active { p.border_subtle } else { p.sidebar_bg };

            group_col = group_col.child(
                div()
                    .id(ElementId::Name(id.into()))
                    .flex_shrink_0()
                    .debug_selector(move || selector.clone())
                    .min_h(px(QUICK_ACTION_MIN_PX))
                    .rounded_sm()
                    .border_1()
                    .border_color(item_border)
                    .bg(item_bg)
                    .overflow_hidden()
                    .flex()
                    .items_stretch()
                    .cursor_pointer()
                    .hover(move |s| {
                        if active {
                            s
                        } else {
                            s.bg(p.elevated_bg).border_color(p.border_subtle)
                        }
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        on_select(this, section, window, cx);
                    }))
                    .child(
                        div()
                            .w(px(3.0))
                            .flex_shrink_0()
                            .when(active, |bar| bar.bg(p.accent_bg)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px_2()
                            .flex()
                            .items_center()
                            .when(collapsed, |row| row.justify_center().gap_1())
                            .when(!collapsed, |row| row.justify_between().gap_2())
                            .child(
                                div()
                                    .when(!collapsed, |row| row.flex_1().min_w_0())
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(icon_weighted(section.icon(), icon_weight, 16.0, icon_color))
                                    .when(collapsed, |row| {
                                        row.when_some(badge_count, |r, (tone, _)| {
                                            let (_, _, dot_color) = tone.colors(p);
                                            r.child(div().size(px(6.0)).rounded_full().bg(dot_color))
                                        })
                                    })
                                    .when(!collapsed, |row| {
                                        row.child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(FONT_UI)
                                                .text_size(px(TYPE_CAPTION))
                                                .line_height(px(16.0))
                                                .font_weight(if active {
                                                    gpui::FontWeight::SEMIBOLD
                                                } else {
                                                    gpui::FontWeight::MEDIUM
                                                })
                                                .text_color(if active {
                                                    p.text_primary
                                                } else {
                                                    p.text_secondary
                                                })
                                                .child(section.label()),
                                        )
                                    }),
                            )
                            .when(!collapsed, |row| {
                                row.when_some(badge_count, |r, (tone, count)| {
                                    r.child(render_count_pill(p, tone, count))
                                })
                            }),
                    ),
            );
        }

        nav_body = nav_body.child(group_col);
    }

    let (theme_icon, theme_label) = match p.mode {
        ThemeMode::Light => (IconName::Moon, "Modo oscuro"),
        ThemeMode::Dark => (IconName::Sun, "Modo claro"),
    };

    div()
        .id("workspace-nav-bar")
        .debug_selector(|| "workspace-nav-bar".to_string())
        .w(px(sidebar_w))
        .flex_shrink_0()
        .h_full()
        .border_r_1()
        .border_color(p.border_subtle)
        .bg(p.sidebar_bg)
        .flex()
        .flex_col()
        // Brand / Workspace identity header
        .child(
            div()
                .px_3()
                .py_3()
                .border_b_1()
                .border_color(p.border_subtle)
                .flex()
                .items_center()
                .when(collapsed, |h| h.justify_center())
                .gap_2p5()
                .child(
                    div()
                        .size(px(32.0))
                        .flex_shrink_0()
                        .rounded_sm()
                        .bg(p.accent_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_weighted(
                            IconName::Warehouse,
                            IconWeight::Bold,
                            18.0,
                            p.accent_fg,
                        )),
                )
                .when(!collapsed, |header| {
                    header.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .truncate()
                                    .font_family(FONT_DISPLAY)
                                    .text_size(px(TYPE_BODY))
                                    .line_height(px(20.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(p.text_primary)
                                    .child(ws_title),
                            )
                            .child(div().self_start().child(render_tech_tag(p, role_badge))),
                    )
                }),
        )
        .child(nav_body)
        // Footer controls: Light/Dark switch + Sidebar collapse
        .child(
            div()
                .p_2()
                .border_t_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .id("sidebar-theme-toggle")
                        .debug_selector(|| "sidebar-theme-toggle".to_string())
                        .min_h(px(QUICK_ACTION_MIN_PX))
                        .px_2p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(p.border_subtle)
                        .bg(p.surface_bg)
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(16.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.text_primary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.elevated_bg))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_toggle_theme(this, window, cx);
                        }))
                        .child(icon(theme_icon, 16.0, p.text_primary))
                        .when(!collapsed, |row| row.child(theme_label)),
                )
                .when(show_logout, |footer| {
                    footer.child(
                        div()
                            .id("sidebar-logout-btn")
                            .debug_selector(|| "sidebar-logout-btn".to_string())
                            .min_h(px(QUICK_ACTION_MIN_PX))
                            .px_2p5()
                            .rounded_sm()
                            .bg(p.sidebar_bg)
                            .font_family(FONT_UI)
                            .text_size(px(TYPE_CAPTION))
                            .line_height(px(16.0))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(p.text_secondary)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_2()
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.elevated_bg).text_color(p.text_primary))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                on_logout(this, window, cx);
                            }))
                            .child(icon(IconName::ArrowLeft, 16.0, p.text_secondary))
                            .when(!collapsed, |row| row.child("Cerrar sesión")),
                    )
                })
                .child(
                    div()
                        .id("sidebar-collapse-toggle")
                        .debug_selector(|| "sidebar-collapse-toggle".to_string())
                        .min_h(px(QUICK_ACTION_MIN_PX))
                        .px_2p5()
                        .rounded_sm()
                        .bg(p.sidebar_bg)
                        .font_family(FONT_UI)
                        .text_size(px(TYPE_CAPTION))
                        .line_height(px(16.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(p.text_secondary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.elevated_bg).text_color(p.text_primary))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            on_toggle_collapse(this, window, cx);
                        }))
                        .child(icon(IconName::SidebarSimple, 16.0, p.text_secondary))
                        .when(!collapsed, |row| row.child("Contraer panel")),
                ),
        )
}
