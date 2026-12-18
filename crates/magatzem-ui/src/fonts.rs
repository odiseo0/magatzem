use std::borrow::Cow;

use gpui::{App, Result};

/// Display font family for headings, section titles, and KPI numerals (DIN-inspired industrial signage).
pub const FONT_DISPLAY: &str = "Barlow";

/// Primary UI font family for body copy, navigation, tables, forms, SKUs, and metrics.
pub const FONT_UI: &str = "IBM Plex Sans";

const EMBEDDED_FONT_BUFFERS: [&[u8]; 8] = [
    include_bytes!("../assets/fonts/Barlow-Regular.ttf"),
    include_bytes!("../assets/fonts/Barlow-Medium.ttf"),
    include_bytes!("../assets/fonts/Barlow-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Barlow-Bold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Regular.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Medium.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/IBMPlexSans-Bold.ttf"),
];

/// Returns all embedded TTF font buffers (`Barlow` and `IBM Plex Sans`, weights 400–700).
#[must_use]
pub fn embedded_font_buffers() -> &'static [&'static [u8]] {
    &EMBEDDED_FONT_BUFFERS
}

/// Registers the embedded `Barlow` and `IBM Plex Sans` fonts with GPUI's `TextSystem`.
///
/// Safe to call once during desktop/mobile startup without performing disk or network I/O.
pub fn register_embedded_fonts(cx: &App) -> Result<()> {
    let fonts = EMBEDDED_FONT_BUFFERS
        .iter()
        .map(|bytes| Cow::Borrowed(*bytes))
        .collect();
    cx.text_system().add_fonts(fonts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_ttf_buffers_have_valid_sfnt_headers() {
        assert_eq!(EMBEDDED_FONT_BUFFERS.len(), 8);
        for buf in EMBEDDED_FONT_BUFFERS {
            assert!(buf.len() > 10_000, "font buffer unexpectedly small");
            let header = &buf[0..4];
            assert!(
                header == [0x00, 0x01, 0x00, 0x00] || header == b"OTTO",
                "unexpected SFNT header: {header:?}"
            );
        }
    }
}
