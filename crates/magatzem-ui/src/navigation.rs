use gpui::prelude::FluentBuilder;
use gpui::{
    Context, ElementId, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use magatzem_core::{WorkspacePermissions, WorkspaceRole};

use crate::theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

/// Top-level workspace sections rendered in the persistent desktop navigation bar.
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

    /// Explicit icon + Spanish label (never color alone, `laws-of-ux`).
    #[must_use]
    pub const fn icon_and_label(self) -> (&'static str, &'static str) {
        match self {
            Self::Dashboard => ("▣", "Tablero"),
            Self::Catalog => ("▤", "Catálogo"),
            Self::ItemDetail => ("⌕", "Ficha"),
            Self::CycleCount => ("⌗", "Conteo Rápido"),
            Self::Restock => ("↻", "Reposición"),
            Self::Receiving => ("⇩", "Recepción"),
            Self::Incidents => ("▲", "Incidencias"),
            Self::Analytics => ("◷", "Analítica"),
            Self::Admin => ("⚙", "Administración"),
            Self::Review => ("⚑", "Por revisar"),
        }
    }

    /// Evaluates whether the current workspace role and RBAC permissions allow accessing this tab.
    ///
    /// Note: `WorkspaceRole::Integration` is **never** treated as `WorkspaceRole::Owner`.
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
            Self::Review => pending_review_total > 0 || perms.can_manage(),
        }
    }
}

/// Returns the ordered list of top-bar sections permitted for `role` and `perms`.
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

/// Renders the persistent permission-aware navigation strip across sections.
#[allow(clippy::too_many_arguments)]
pub fn render_navigation_bar<V: Render>(
    palette: WarehousePalette,
    workspace_name: &str,
    role: WorkspaceRole,
    permissions: WorkspacePermissions,
    active_section: AppSection,
    open_incidents: usize,
    pending_review_total: usize,
    cx: &mut Context<V>,
    on_select: impl Fn(&mut V, AppSection, &mut Window, &mut Context<V>) + Clone + 'static,
) -> impl IntoElement {
    let sections = visible_sections(role, permissions, pending_review_total);
    let effective_active = match active_section {
        AppSection::ItemDetail => AppSection::Catalog,
        other => other,
    };

    let role_badge = match role {
        WorkspaceRole::Owner => "Propietario",
        WorkspaceRole::Member => "Operador",
        WorkspaceRole::Integration => "Integración",
    };

    let mut tabs = div().flex().flex_wrap().items_center().gap_2();
    for section in sections {
        let (icon, label) = section.icon_and_label();
        let active = effective_active == section;
        let id = format!("nav-tab-{}", section.slug());
        let selector = id.clone();
        let badge_count = match section {
            AppSection::Incidents if open_incidents > 0 => Some(open_incidents),
            AppSection::Review if pending_review_total > 0 => Some(pending_review_total),
            _ => None,
        };
        let on_select = on_select.clone();

        tabs = tabs.child(
            div()
                .id(ElementId::Name(id.into()))
                .debug_selector(move || selector.clone())
                .min_h(px(QUICK_ACTION_MIN_PX))
                .px_3()
                .rounded_md()
                .border_1()
                .border_color(if active {
                    palette.border_active
                } else {
                    palette.border_subtle
                })
                .bg(if active {
                    palette.accent_bg
                } else {
                    palette.elevated_bg
                })
                .text_xs()
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::MEDIUM
                })
                .text_color(if active {
                    palette.accent_fg
                } else {
                    palette.text_primary
                })
                .flex()
                .items_center()
                .gap_1p5()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    on_select(this, section, window, cx);
                }))
                .child(icon)
                .child(label)
                .when_some(badge_count, |el, count| {
                    el.child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .font_features(tabular_nums())
                            .bg(palette.warning_bg)
                            .text_color(palette.warning_fg)
                            .child(count.to_string()),
                    )
                }),
        );
    }

    div()
        .id("workspace-nav-bar")
        .debug_selector(|| "workspace-nav-bar".to_string())
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(palette.border_subtle)
        .bg(palette.surface_bg)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(palette.text_primary)
                        .child(if workspace_name.trim().is_empty() {
                            "Magatzem".to_string()
                        } else {
                            workspace_name.to_string()
                        }),
                )
                .child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .bg(palette.elevated_bg)
                        .text_xs()
                        .text_color(palette.text_muted)
                        .child(role_badge),
                ),
        )
        .child(tabs)
}
