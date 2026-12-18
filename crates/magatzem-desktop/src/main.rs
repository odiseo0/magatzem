// Desktop bootstrap using gpui_platform::application() and QuitMode::LastWindowClosed.
// Source: https://docs.rs/gpui_platform/0.3.0/gpui_platform/fn.application.html
// Source: https://docs.rs/gpui/0.3.0/gpui/enum.QuitMode.html
// Source: https://gpui.rs/docs/platforms/windows/
use gpui::{
    App, AppContext, Bounds, Pixels, QuitMode, Size, TitlebarOptions, WindowBounds,
    WindowOptions, px, size,
};
use gpui_platform::application;
use magatzem_desktop::app_service::{DesktopSyncConfig, resolve_db_path};
use magatzem_desktop::shell::DesktopRootView;
use magatzem_ui::{AppTheme, register_embedded_fonts};

fn default_window_size() -> Size<Pixels> {
    size(px(1240.0), px(780.0))
}

fn minimum_window_size() -> Size<Pixels> {
    size(px(840.0), px(560.0))
}

fn main() {
    let db_path = resolve_db_path();
    let sync_config_res = DesktopSyncConfig::from_env();

    application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            if let Err(err) = register_embedded_fonts(cx) {
                eprintln!("No se pudieron registrar las fuentes embebidas de Magatzem: {err:?}");
            }
            cx.set_global(AppTheme::default());

            let bounds = Bounds::centered(None, default_window_size(), cx);
            let db_path = db_path.clone();
            let sync_config_res = sync_config_res.clone();
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(minimum_window_size()),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Magatzem — Tablero de Estado Diario".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                move |window, cx| {
                    cx.new(|cx| match sync_config_res {
                        Ok(cfg) => DesktopRootView::from_desktop_config(db_path, cfg, window, cx),
                        Err(err_msg) => DesktopRootView::with_fatal_error(err_msg, window, cx),
                    })
                },
            );
            cx.spawn(async move |cx| {
                if let Err(err) = opened.await {
                    eprintln!("No se pudo abrir la ventana principal de Magatzem: {err:?}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_window_dimensions_fit_desktop_layout() {
        let s = default_window_size();
        assert_eq!(s.width, px(1240.0));
        assert_eq!(s.height, px(780.0));
    }
}
