// Desktop bootstrap using gpui_platform::application() and QuitMode::LastWindowClosed.
// Source: https://docs.rs/gpui_platform/0.3.0/gpui_platform/fn.application.html
// Source: https://docs.rs/gpui/0.3.0/gpui/enum.QuitMode.html
// Source: https://gpui.rs/docs/platforms/windows/
use gpui::{
    App, AppContext, Bounds, Pixels, QuitMode, Size, TaskExt, WindowBounds, WindowOptions, px,
    size,
};
use gpui_platform::application;
use magatzem_ui::MagatzemShell;

fn default_window_size() -> Size<Pixels> {
    size(px(1120.0), px(740.0))
}

fn main() {
    application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx: &mut App| {
            let bounds = Bounds::centered(None, default_window_size(), cx);
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    ..Default::default()
                },
                |_, cx| cx.new(|_| MagatzemShell::new()),
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_window_dimensions_fit_desktop_layout() {
        let s = default_window_size();
        assert_eq!(s.width, px(1120.0));
        assert_eq!(s.height, px(740.0));
    }
}
