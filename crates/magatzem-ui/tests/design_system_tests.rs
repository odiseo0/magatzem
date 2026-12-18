use gpui::{
    AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, Rgba, Styled,
    VisualTestContext, Window, div,
};
use magatzem_core::{WorkspacePermissions, WorkspaceRole};
use magatzem_ui::{
    AppSection, AppTheme, BannerTone, ButtonSize, ButtonVariant, IconName, StatusTone, ThemeMode,
    WarehousePalette, active_palette, active_theme, icon, infer_feedback_tone,
    register_embedded_fonts, render_banner, render_button, render_kpi_tile, render_page_header,
    render_status_badge, set_theme, toggle_theme, visible_sections,
};

struct DesignSystemHarness;

impl Render for DesignSystemHarness {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        div()
            .id("ds-harness")
            .size_full()
            .bg(p.app_bg)
            .child(render_page_header(p, "Prueba", Some("Subtítulo".into()), None))
            .child(render_kpi_tile(
                p,
                "ds-kpi",
                None,
                "STOCK",
                "42",
                None,
                IconName::Package,
                StatusTone::Accent,
                true,
                None,
            ))
            .child(render_status_badge(
                p,
                StatusTone::Ok,
                IconName::CheckCircle,
                "En orden",
            ))
            .child(render_banner(
                p,
                None,
                BannerTone::Info,
                IconName::Info,
                "Aviso de prueba",
            ))
            .child(render_button(
                p,
                "ds-btn",
                None,
                "Acción",
                Some(IconName::Warehouse),
                ButtonVariant::Primary,
                ButtonSize::Sm,
                false,
                |_, _, _| {},
            ))
            .child(icon(IconName::Barcode, 16.0, p.text_primary))
    }
}

#[test]
fn sidebar_hides_pending_review_when_zero_and_shows_when_positive() {
    let all = WorkspacePermissions::owner_all();
    let without_review = visible_sections(WorkspaceRole::Owner, all, 0);
    assert!(!without_review.contains(&AppSection::Review));

    let with_review = visible_sections(WorkspaceRole::Owner, all, 2);
    assert!(with_review.contains(&AppSection::Review));
}

#[gpui::test]
async fn theme_defaults_to_light_and_toggles_between_light_and_dark(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| {
        cx.set_global(AppTheme::default());
        assert_eq!(active_theme(cx), ThemeMode::Light);
        let light_bg = active_palette(cx).app_bg;

        let next = toggle_theme(cx);
        assert_eq!(next, ThemeMode::Dark);
        assert_eq!(active_theme(cx), ThemeMode::Dark);
        let dark_bg = active_palette(cx).app_bg;
        assert_ne!(light_bg, dark_bg);

        set_theme(ThemeMode::Light, cx);
        assert_eq!(active_theme(cx), ThemeMode::Light);
    });
}

#[gpui::test]
async fn embedded_fonts_and_components_render_cleanly(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        register_embedded_fonts(cx).expect("embedded Barlow and IBM Plex Sans fonts must load");
    });

    let window = cx
        .update(|cx| cx.open_window(Default::default(), |_, cx| cx.new(|_| DesignSystemHarness)))
        .await
        .unwrap();

    let cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
}

fn srgb_channel_linear(c: f32) -> f64 {
    let v = f64::from(c);
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn relative_luminance(c: Rgba) -> f64 {
    0.2126 * srgb_channel_linear(c.r)
        + 0.7152 * srgb_channel_linear(c.g)
        + 0.0722 * srgb_channel_linear(c.b)
}

fn contrast_ratio(fg: Rgba, bg: Rgba) -> f64 {
    let l1 = relative_luminance(fg);
    let l2 = relative_luminance(bg);
    let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn palettes_meet_wcag_aa_contrast_for_text_and_semantic_controls() {
    for (name, p) in [
        ("light", WarehousePalette::light()),
        ("dark", WarehousePalette::dark()),
    ] {
        let pairs = [
            ("text_primary on app_bg", p.text_primary, p.app_bg),
            ("text_primary on surface_bg", p.text_primary, p.surface_bg),
            ("text_primary on sidebar_bg", p.text_primary, p.sidebar_bg),
            ("text_secondary on app_bg", p.text_secondary, p.app_bg),
            ("text_secondary on surface_bg", p.text_secondary, p.surface_bg),
            ("text_secondary on elevated_bg", p.text_secondary, p.elevated_bg),
            ("text_muted on surface_bg", p.text_muted, p.surface_bg),
            ("text_muted on app_bg", p.text_muted, p.app_bg),
            ("accent_fg on accent_bg", p.accent_fg, p.accent_bg),
            ("accent_fg on accent_hover_bg", p.accent_fg, p.accent_hover_bg),
            ("ink_btn_fg on ink_btn_bg", p.ink_btn_fg, p.ink_btn_bg),
            ("ink_btn_fg on ink_hover_bg", p.ink_btn_fg, p.ink_hover_bg),
            ("accent_soft_fg on accent_soft_bg", p.accent_soft_fg, p.accent_soft_bg),
            ("ok_fg on ok_bg", p.ok_fg, p.ok_bg),
            ("warning_fg on warning_bg", p.warning_fg, p.warning_bg),
            ("critical_fg on critical_bg", p.critical_fg, p.critical_bg),
            ("critical_fg on critical_hover_bg", p.critical_fg, p.critical_hover_bg),
        ];
        for (pair_name, fg, bg) in pairs {
            let ratio = contrast_ratio(fg, bg);
            assert!(
                ratio >= 4.5,
                "{name} palette failed WCAG AA (>= 4.5) for {pair_name}: {ratio:.2}"
            );
        }
    }
}

#[test]
fn infer_feedback_tone_classifies_errors_warnings_successes_and_info() {
    assert_eq!(
        infer_feedback_tone("No se pudo guardar el artículo en disco"),
        (BannerTone::Critical, IconName::XCircle)
    );
    assert_eq!(
        infer_feedback_tone("Stock insuficiente en servidor"),
        (BannerTone::Critical, IconName::XCircle)
    );
    assert_eq!(
        infer_feedback_tone("Solo se pueden recibir órdenes enviadas o en recepción."),
        (BannerTone::Critical, IconName::XCircle)
    );
    assert_eq!(
        infer_feedback_tone("Solo el propietario del almacén puede administrar miembros."),
        (BannerTone::Critical, IconName::XCircle)
    );
    assert_eq!(
        infer_feedback_tone("Los artículos caducables requieren lote y fecha de caducidad."),
        (BannerTone::Critical, IconName::XCircle)
    );
    assert_eq!(
        infer_feedback_tone("Sin conexión: la analítica requiere conexión con el servidor."),
        (BannerTone::Warning, IconName::Warning)
    );
    assert_eq!(
        infer_feedback_tone("No hay conexión configurada en este perfil."),
        (BannerTone::Warning, IconName::Warning)
    );
    assert_eq!(
        infer_feedback_tone("Artículo guardado localmente."),
        (BannerTone::Ok, IconName::CheckCircle)
    );
    assert_eq!(
        infer_feedback_tone("Lote puesto en cuarentena."),
        (BannerTone::Ok, IconName::CheckCircle)
    );
    assert_eq!(
        infer_feedback_tone("Plantilla «Ferretería» aplicada localmente."),
        (BannerTone::Ok, IconName::CheckCircle)
    );
    assert_eq!(
        infer_feedback_tone("Consultando catálogo maestro"),
        (BannerTone::Info, IconName::Info)
    );
}
