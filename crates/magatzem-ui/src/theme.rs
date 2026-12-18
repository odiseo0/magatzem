use std::sync::{Arc, LazyLock};

use gpui::{App, FontFeatures, Global, Rgba, rgb};

/// Minimum touch/click target size for `-1`/`+1` quick actions and controls (Fitts's Law).
pub const QUICK_ACTION_MIN_PX: f32 = 36.0;

/// Sidebar dimensions when expanded vs. collapsed.
pub const SIDEBAR_EXPANDED_PX: f32 = 224.0;
pub const SIDEBAR_COLLAPSED_PX: f32 = 60.0;

/// Strict 4-step typography scale (multiples of 4 px, minimum 12 px per `DESIGN-RULES.md`).
pub const TYPE_CAPTION: f32 = 12.0;
pub const TYPE_BODY: f32 = 16.0;
pub const TYPE_SUBHEADING: f32 = 20.0;
pub const TYPE_TITLE: f32 = 24.0;
pub const TYPE_KPI: f32 = 28.0;
pub const TYPE_DISPLAY: f32 = 32.0;

/// Industrial corner radii defined in `DESIGN.md`.
pub const RADIUS_TAG: f32 = 2.0;
pub const RADIUS_CONTROL: f32 = 4.0;
pub const RADIUS_PANEL: f32 = 6.0;

/// Active visual theme mode (`Light` by default, switchable to `Dark` from the sidebar).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

impl ThemeMode {
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }
}

/// Global GPUI theme state shared across all windows and views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AppTheme {
    pub mode: ThemeMode,
}

impl Global for AppTheme {}

/// Returns the active [`ThemeMode`], defaulting to [`ThemeMode::Light`] when no global is set.
#[must_use]
pub fn active_theme(cx: &App) -> ThemeMode {
    cx.try_global::<AppTheme>().map(|t| t.mode).unwrap_or_default()
}

/// Returns the active [`WarehousePalette`] derived from [`active_theme`].
#[must_use]
pub fn active_palette(cx: &App) -> WarehousePalette {
    WarehousePalette::from_mode(active_theme(cx))
}

/// Toggles [`AppTheme`] between Light and Dark and refreshes all open GPUI windows.
pub fn toggle_theme(cx: &mut App) -> ThemeMode {
    let next = active_theme(cx).toggled();
    cx.set_global(AppTheme { mode: next });
    cx.refresh_windows();
    next
}

/// Sets a specific [`ThemeMode`] globally and refreshes all open GPUI windows.
pub fn set_theme(mode: ThemeMode, cx: &mut App) {
    cx.set_global(AppTheme { mode });
    cx.refresh_windows();
}

/// Industrial signage palette (black/white primary structure + signal orange focal accent).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WarehousePalette {
    pub mode: ThemeMode,
    pub app_bg: Rgba,
    pub sidebar_bg: Rgba,
    pub surface_bg: Rgba,
    pub elevated_bg: Rgba,
    pub border_subtle: Rgba,
    pub border_strong: Rgba,
    pub border_active: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_muted: Rgba,
    pub accent_bg: Rgba,
    pub accent_hover_bg: Rgba,
    pub accent_fg: Rgba,
    pub accent_soft_bg: Rgba,
    pub accent_soft_fg: Rgba,
    pub ink_btn_bg: Rgba,
    pub ink_hover_bg: Rgba,
    pub ink_btn_fg: Rgba,
    pub critical_bg: Rgba,
    pub critical_hover_bg: Rgba,
    pub critical_fg: Rgba,
    pub critical_border: Rgba,
    pub warning_bg: Rgba,
    pub warning_fg: Rgba,
    pub warning_border: Rgba,
    pub ok_bg: Rgba,
    pub ok_fg: Rgba,
    pub ok_border: Rgba,
}

impl WarehousePalette {
    /// Selects the palette matching `mode`.
    #[must_use]
    pub fn from_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }

    /// Default light industrial signage palette («Etiqueta Técnica»).
    #[must_use]
    pub fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            app_bg: rgb(0xf4f4f1),
            sidebar_bg: rgb(0xeaeae4),
            surface_bg: rgb(0xffffff),
            elevated_bg: rgb(0xefefea),
            border_subtle: rgb(0xd6d6ce),
            border_strong: rgb(0x111111),
            border_active: rgb(0xd43d0a),
            text_primary: rgb(0x111111),
            text_secondary: rgb(0x40403c),
            text_muted: rgb(0x63635e),
            accent_bg: rgb(0xd43d0a),
            accent_hover_bg: rgb(0xb83307),
            accent_fg: rgb(0xffffff),
            accent_soft_bg: rgb(0xfdeee7),
            accent_soft_fg: rgb(0xb83608),
            ink_btn_bg: rgb(0x111111),
            ink_hover_bg: rgb(0x2b2b28),
            ink_btn_fg: rgb(0xffffff),
            critical_bg: rgb(0xfdecec),
            critical_hover_bg: rgb(0xfad6d6),
            critical_fg: rgb(0xb42318),
            critical_border: rgb(0xd92d20),
            warning_bg: rgb(0xfef3e6),
            warning_fg: rgb(0xb54708),
            warning_border: rgb(0xe64810),
            ok_bg: rgb(0xecf5ee),
            ok_fg: rgb(0x1f5c38),
            ok_border: rgb(0x3e7d55),
        }
    }

    /// High-contrast dark warehouse palette («Orion N5 / Carbón Industrial»).
    #[must_use]
    pub fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            app_bg: rgb(0x111111),
            sidebar_bg: rgb(0x161615),
            surface_bg: rgb(0x191918),
            elevated_bg: rgb(0x232321),
            border_subtle: rgb(0x2e2e2b),
            border_strong: rgb(0xe5e5e0),
            border_active: rgb(0xff5a1f),
            text_primary: rgb(0xf5f5f2),
            text_secondary: rgb(0xc7c7c1),
            text_muted: rgb(0x9a9a93),
            accent_bg: rgb(0xff5a1f),
            accent_hover_bg: rgb(0xe64b12),
            accent_fg: rgb(0x111111),
            accent_soft_bg: rgb(0x33190e),
            accent_soft_fg: rgb(0xff8a5c),
            ink_btn_bg: rgb(0xf5f5f2),
            ink_hover_bg: rgb(0xdfdfd8),
            ink_btn_fg: rgb(0x111111),
            critical_bg: rgb(0x331616),
            critical_hover_bg: rgb(0x451c1c),
            critical_fg: rgb(0xfca5a5),
            critical_border: rgb(0xdc2626),
            warning_bg: rgb(0x332010),
            warning_fg: rgb(0xfdba74),
            warning_border: rgb(0xf97316),
            ok_bg: rgb(0x14291e),
            ok_fg: rgb(0x86efac),
            ok_border: rgb(0x2e7d4f),
        }
    }
}

/// Returns OpenType `tnum` (`tabular-nums`) features for aligned quantities, thresholds, and counts.
///
/// Source: https://docs.rs/gpui/0.3.0/gpui/struct.FontFeatures.html
#[must_use]
pub fn tabular_nums() -> FontFeatures {
    static TABULAR_NUMS: LazyLock<Arc<Vec<(String, u32)>>> =
        LazyLock::new(|| Arc::new(vec![("tnum".to_string(), 1)]));
    FontFeatures(TABULAR_NUMS.clone())
}
