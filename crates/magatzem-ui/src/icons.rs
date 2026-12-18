use gpui::{IntoElement, Rgba, Styled, px, svg};

/// Supported Phosphor icon weights (`DESIGN.md`: Regular for standard UI, Bold for active/focal emphasis).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconWeight {
    Regular,
    Bold,
}

/// Strongly typed subset of `@phosphor-icons/core` (MIT) bundled offline in `crates/magatzem-ui/assets/icons/phosphor/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconName {
    SquaresFour,
    Package,
    ClipboardText,
    ArrowsClockwise,
    Truck,
    Warning,
    ChartBar,
    SlidersHorizontal,
    Flag,
    SidebarSimple,
    Sun,
    Moon,
    Warehouse,
    MagnifyingGlass,
    Barcode,
    QrCode,
    Broadcast,
    Camera,
    Printer,
    MapPin,
    CheckCircle,
    Check,
    XCircle,
    X,
    Clock,
    ShieldWarning,
    WifiSlash,
    Info,
    Plus,
    Minus,
    ArrowRight,
    ArrowLeft,
    ArrowsLeftRight,
    Copy,
    Trash,
    Key,
    Users,
    Buildings,
    Cube,
    Wrench,
}

impl IconName {
    /// Returns every bundled icon variant (useful for completeness tests).
    #[must_use]
    pub const fn all() -> &'static [Self] {
        &[
            Self::SquaresFour,
            Self::Package,
            Self::ClipboardText,
            Self::ArrowsClockwise,
            Self::Truck,
            Self::Warning,
            Self::ChartBar,
            Self::SlidersHorizontal,
            Self::Flag,
            Self::SidebarSimple,
            Self::Sun,
            Self::Moon,
            Self::Warehouse,
            Self::MagnifyingGlass,
            Self::Barcode,
            Self::QrCode,
            Self::Broadcast,
            Self::Camera,
            Self::Printer,
            Self::MapPin,
            Self::CheckCircle,
            Self::Check,
            Self::XCircle,
            Self::X,
            Self::Clock,
            Self::ShieldWarning,
            Self::WifiSlash,
            Self::Info,
            Self::Plus,
            Self::Minus,
            Self::ArrowRight,
            Self::ArrowLeft,
            Self::ArrowsLeftRight,
            Self::Copy,
            Self::Trash,
            Self::Key,
            Self::Users,
            Self::Buildings,
            Self::Cube,
            Self::Wrench,
        ]
    }

    /// Returns the raw SVG bytes for this icon in the requested [`IconWeight`].
    #[must_use]
    pub const fn svg_bytes(self, weight: IconWeight) -> &'static [u8] {
        match (self, weight) {
            (Self::SquaresFour, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/squares-four.svg")
            }
            (Self::SquaresFour, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/squares-four-bold.svg")
            }
            (Self::Package, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/package.svg")
            }
            (Self::Package, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/package-bold.svg")
            }
            (Self::ClipboardText, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/clipboard-text.svg")
            }
            (Self::ClipboardText, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/clipboard-text-bold.svg")
            }
            (Self::ArrowsClockwise, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/arrows-clockwise.svg")
            }
            (Self::ArrowsClockwise, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/arrows-clockwise-bold.svg")
            }
            (Self::Truck, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/truck.svg")
            }
            (Self::Truck, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/truck-bold.svg")
            }
            (Self::Warning, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/warning.svg")
            }
            (Self::Warning, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/warning-bold.svg")
            }
            (Self::ChartBar, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/chart-bar.svg")
            }
            (Self::ChartBar, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/chart-bar-bold.svg")
            }
            (Self::SlidersHorizontal, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/sliders-horizontal.svg")
            }
            (Self::SlidersHorizontal, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/sliders-horizontal-bold.svg")
            }
            (Self::Flag, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/flag.svg")
            }
            (Self::Flag, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/flag-bold.svg")
            }
            (Self::SidebarSimple, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/sidebar-simple.svg")
            }
            (Self::SidebarSimple, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/sidebar-simple-bold.svg")
            }
            (Self::Sun, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/sun.svg")
            }
            (Self::Sun, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/sun-bold.svg")
            }
            (Self::Moon, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/moon.svg")
            }
            (Self::Moon, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/moon-bold.svg")
            }
            (Self::Warehouse, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/warehouse.svg")
            }
            (Self::Warehouse, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/warehouse-bold.svg")
            }
            (Self::MagnifyingGlass, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/magnifying-glass.svg")
            }
            (Self::MagnifyingGlass, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/magnifying-glass-bold.svg")
            }
            (Self::Barcode, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/barcode.svg")
            }
            (Self::Barcode, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/barcode-bold.svg")
            }
            (Self::QrCode, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/qr-code.svg")
            }
            (Self::QrCode, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/qr-code-bold.svg")
            }
            (Self::Broadcast, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/broadcast.svg")
            }
            (Self::Broadcast, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/broadcast-bold.svg")
            }
            (Self::Camera, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/camera.svg")
            }
            (Self::Camera, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/camera-bold.svg")
            }
            (Self::Printer, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/printer.svg")
            }
            (Self::Printer, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/printer-bold.svg")
            }
            (Self::MapPin, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/map-pin.svg")
            }
            (Self::MapPin, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/map-pin-bold.svg")
            }
            (Self::CheckCircle, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/check-circle.svg")
            }
            (Self::CheckCircle, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/check-circle-bold.svg")
            }
            (Self::Check, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/check.svg")
            }
            (Self::Check, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/check-bold.svg")
            }
            (Self::XCircle, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/x-circle.svg")
            }
            (Self::XCircle, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/x-circle-bold.svg")
            }
            (Self::X, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/x.svg")
            }
            (Self::X, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/x-bold.svg")
            }
            (Self::Clock, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/clock.svg")
            }
            (Self::Clock, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/clock-bold.svg")
            }
            (Self::ShieldWarning, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/shield-warning.svg")
            }
            (Self::ShieldWarning, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/shield-warning-bold.svg")
            }
            (Self::WifiSlash, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/wifi-slash.svg")
            }
            (Self::WifiSlash, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/wifi-slash-bold.svg")
            }
            (Self::Info, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/info.svg")
            }
            (Self::Info, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/info-bold.svg")
            }
            (Self::Plus, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/plus.svg")
            }
            (Self::Plus, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/plus-bold.svg")
            }
            (Self::Minus, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/minus.svg")
            }
            (Self::Minus, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/minus-bold.svg")
            }
            (Self::ArrowRight, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/arrow-right.svg")
            }
            (Self::ArrowRight, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/arrow-right-bold.svg")
            }
            (Self::ArrowLeft, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/arrow-left.svg")
            }
            (Self::ArrowLeft, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/arrow-left-bold.svg")
            }
            (Self::ArrowsLeftRight, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/arrows-left-right.svg")
            }
            (Self::ArrowsLeftRight, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/arrows-left-right-bold.svg")
            }
            (Self::Copy, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/copy.svg")
            }
            (Self::Copy, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/copy-bold.svg")
            }
            (Self::Trash, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/trash.svg")
            }
            (Self::Trash, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/trash-bold.svg")
            }
            (Self::Key, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/key.svg")
            }
            (Self::Key, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/key-bold.svg")
            }
            (Self::Users, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/users.svg")
            }
            (Self::Users, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/users-bold.svg")
            }
            (Self::Buildings, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/buildings.svg")
            }
            (Self::Buildings, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/buildings-bold.svg")
            }
            (Self::Cube, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/cube.svg")
            }
            (Self::Cube, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/cube-bold.svg")
            }
            (Self::Wrench, IconWeight::Regular) => {
                include_bytes!("../assets/icons/phosphor/regular/wrench.svg")
            }
            (Self::Wrench, IconWeight::Bold) => {
                include_bytes!("../assets/icons/phosphor/bold/wrench-bold.svg")
            }
        }
    }
}

/// Renders a Phosphor `Regular` SVG icon tinted with `color`.
#[must_use]
pub fn icon(name: IconName, size_px: f32, color: Rgba) -> impl IntoElement {
    icon_weighted(name, IconWeight::Regular, size_px, color)
}

/// Renders a Phosphor SVG icon in the given [`IconWeight`], always applying `.text_color(color)` so GPUI paints it.
#[must_use]
pub fn icon_weighted(
    name: IconName,
    weight: IconWeight,
    size_px: f32,
    color: Rgba,
) -> impl IntoElement {
    svg()
        .data(name.svg_bytes(weight))
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_phosphor_icons_embed_valid_svg_markup() {
        for name in IconName::all() {
            for weight in [IconWeight::Regular, IconWeight::Bold] {
                let raw = std::str::from_utf8(name.svg_bytes(weight)).expect("utf8 svg");
                assert!(raw.starts_with("<svg"), "missing <svg for {name:?}/{weight:?}");
                assert!(raw.contains("<path"), "missing <path for {name:?}/{weight:?}");
            }
        }
    }
}
