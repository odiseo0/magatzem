use std::sync::{Arc, LazyLock};

use gpui::{FontFeatures, Rgba, rgb};

/// Minimum touch/click target size for `-1`/`+1` quick actions (Fitts's Law).
pub const QUICK_ACTION_MIN_PX: f32 = 36.0;

/// High-contrast warehouse palette optimized for rapid scanning without relying on color alone.
#[derive(Debug, Clone, Copy)]
pub struct WarehousePalette {
    pub app_bg: Rgba,
    pub surface_bg: Rgba,
    pub elevated_bg: Rgba,
    pub border_subtle: Rgba,
    pub border_active: Rgba,
    pub text_primary: Rgba,
    pub text_muted: Rgba,
    pub accent_bg: Rgba,
    pub accent_fg: Rgba,
    pub critical_bg: Rgba,
    pub critical_fg: Rgba,
    pub warning_bg: Rgba,
    pub warning_fg: Rgba,
    pub ok_bg: Rgba,
    pub ok_fg: Rgba,
    pub banner_bg: Rgba,
    pub banner_border: Rgba,
}

impl WarehousePalette {
    /// Default dark warehouse palette with high-contrast text and badges.
    #[must_use]
    pub fn dark() -> Self {
        Self {
            app_bg: rgb(0x111318),
            surface_bg: rgb(0x191d24),
            elevated_bg: rgb(0x222731),
            border_subtle: rgb(0x2d3340),
            border_active: rgb(0x60a5fa),
            text_primary: rgb(0xf4f4f5),
            text_muted: rgb(0xa1a1aa),
            accent_bg: rgb(0x2563eb),
            accent_fg: rgb(0xffffff),
            critical_bg: rgb(0x451a1d),
            critical_fg: rgb(0xfca5a5),
            warning_bg: rgb(0x422b12),
            warning_fg: rgb(0xfcd34d),
            ok_bg: rgb(0x133326),
            ok_fg: rgb(0x86efac),
            banner_bg: rgb(0x3b1f24),
            banner_border: rgb(0xf87171),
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
