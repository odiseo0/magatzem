use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    ParentElement, Render, Styled, Task, Window, div,
};
use magatzem_storage::StorageResult;
use magatzem_ui::{DailyDashboardView, DashboardData, HardwareBridge, QuickAdjustRequest};

use crate::app_service::{DesktopAppService, format_storage_error, local_civil_date};
use crate::hardware::DesktopHardwareBridge;

/// Root desktop view coordinating `DailyDashboardView` with off-UI-thread SQLite tasks.
///
/// Sources:
/// - https://docs.rs/gpui/0.3.0/gpui/struct.Context.html#method.spawn
/// - https://docs.rs/gpui/0.3.0/gpui/struct.AsyncApp.html#method.background_spawn
/// - https://docs.rs/gpui/0.3.0/gpui/struct.WeakEntity.html#method.update
/// - https://docs.rs/gpui/0.3.0/gpui/trait.Focusable.html
pub struct DesktopRootView {
    dashboard: Entity<DailyDashboardView>,
    service: Option<DesktopAppService>,
    pending_adjustments: VecDeque<QuickAdjustRequest>,
    init_task: Option<Task<()>>,
    worker_task: Option<Task<()>>,
}

impl DesktopRootView {
    /// Opens SQLite asynchronously off the UI thread (seeding demo data if empty) and focuses the dashboard.
    pub fn from_db_path(
        db_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let date = local_civil_date();
        Self::init_with_loader(window, cx, move || {
            let service = DesktopAppService::open(&db_path, date)?;
            let data = service.load_dashboard(date)?;
            Ok((service, data))
        })
    }

    /// Opens desktop SQLite off the UI thread honoring debug/`MAGATZEM_DEMO_SEED` seeding rules.
    pub fn from_desktop_db_path(
        db_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let date = local_civil_date();
        Self::init_with_loader(window, cx, move || {
            let service = DesktopAppService::open_for_desktop(&db_path, date)?;
            let data = service.load_dashboard(date)?;
            Ok((service, data))
        })
    }

    /// Mounts the dashboard backed by an already opened `DesktopAppService`, loading data off the UI thread.
    pub fn with_service(
        service: DesktopAppService,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let date = local_civil_date();
        Self::init_with_loader(window, cx, move || {
            let data = service.load_dashboard(date)?;
            Ok((service, data))
        })
    }

    /// Returns a handle to the mounted `DailyDashboardView`.
    #[must_use]
    pub fn dashboard(&self) -> &Entity<DailyDashboardView> {
        &self.dashboard
    }

    fn init_with_loader(
        window: &mut Window,
        cx: &mut Context<Self>,
        loader: impl FnOnce() -> StorageResult<(DesktopAppService, DashboardData)> + Send + 'static,
    ) -> Self {
        let mut root = Self::new_unloaded(window, cx);
        root.init_task = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { loader() }).await;
            let _ = this.update(cx, |root, cx| root.finish_initial_load(result, cx));
        }));
        root
    }

    fn new_unloaded(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hid_bridge = Arc::new(Mutex::new(DesktopHardwareBridge::default()));
        let root_weak = cx.weak_entity();

        let dashboard = cx.new(|cx| {
            let mut view = DailyDashboardView::new(DashboardData::default(), cx)
                .with_on_adjust(Arc::new(move |req, _window, cx| {
                    let _ = root_weak.update(cx, |root, cx| {
                        root.enqueue_adjust(req, cx);
                    });
                }))
                .with_on_hid_key(Arc::new(move |event: &KeyDownEvent| {
                    handle_hid_key_event(&hid_bridge, event)
                }));
            view.set_loading(true, cx);
            view
        });

        let focus_handle = dashboard.focus_handle(cx);
        window.focus(&focus_handle, cx);

        Self {
            dashboard,
            service: None,
            pending_adjustments: VecDeque::new(),
            init_task: None,
            worker_task: None,
        }
    }

    fn finish_initial_load(
        &mut self,
        result: StorageResult<(DesktopAppService, DashboardData)>,
        cx: &mut Context<Self>,
    ) {
        self.init_task = None;
        match result {
            Ok((service, data)) => {
                self.service = Some(service);
                self.dashboard.update(cx, |view, cx| {
                    view.replace_data(data, cx);
                    view.set_feedback(None, cx);
                });
                if !self.pending_adjustments.is_empty() && self.worker_task.is_none() {
                    self.start_adjust_worker(cx);
                }
            }
            Err(err) => {
                let msg = format_storage_error(&err);
                self.dashboard.update(cx, |view, cx| {
                    view.set_fatal_error(Some(msg.into()), cx);
                });
            }
        }
        cx.notify();
    }

    fn enqueue_adjust(&mut self, req: QuickAdjustRequest, cx: &mut Context<Self>) {
        self.pending_adjustments.push_back(req);
        if self.worker_task.is_none() && self.service.is_some() {
            self.start_adjust_worker(cx);
        }
    }

    fn start_adjust_worker(&mut self, cx: &mut Context<Self>) {
        self.worker_task = Some(cx.spawn(async move |this, cx| {
            loop {
                let next_job = this
                    .update(cx, |root, _cx| {
                        let service = root.service.clone()?;
                        let req = root.pending_adjustments.pop_front()?;
                        Some((service, req))
                    })
                    .ok()
                    .flatten();

                let Some((service, req)) = next_job else {
                    let _ = this.update(cx, |root, _cx| {
                        root.worker_task = None;
                    });
                    break;
                };

                let date = local_civil_date();
                let outcome = cx
                    .background_spawn(async move {
                        match service.apply_quick_adjust(req, date) {
                            Ok(data) => Ok(data),
                            Err(err) => {
                                let reloaded = service.load_dashboard(date).ok();
                                Err((err, reloaded))
                            }
                        }
                    })
                    .await;

                let updated = this.update(cx, |root, cx| {
                    let queue_drained = root.pending_adjustments.is_empty();
                    match outcome {
                        Ok(data) => {
                            if queue_drained {
                                root.dashboard.update(cx, |view, cx| {
                                    view.replace_data(data, cx);
                                });
                            }
                        }
                        Err((err, reloaded)) => {
                            let msg = format_storage_error(&err);
                            root.dashboard.update(cx, |view, cx| {
                                if queue_drained
                                    && let Some(data) = reloaded
                                {
                                    view.replace_data(data, cx);
                                }
                                view.set_feedback(Some(msg.into()), cx);
                            });
                        }
                    }
                    cx.notify();
                });

                if updated.is_err() {
                    break;
                }
            }
        }));
    }
}

impl Focusable for DesktopRootView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.dashboard.focus_handle(cx)
    }
}

impl Render for DesktopRootView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.dashboard.clone())
    }
}

fn handle_hid_key_event(
    hid_bridge: &Arc<Mutex<DesktopHardwareBridge>>,
    event: &KeyDownEvent,
) -> Option<String> {
    if event.is_held {
        if let Ok(mut bridge) = hid_bridge.lock() {
            bridge.reset_decoder();
        }
        return None;
    }

    if (event.keystroke.modifiers.control
        || event.keystroke.modifiers.alt
        || event.keystroke.modifiers.platform)
        && !event.prefer_character_input
    {
        if let Ok(mut bridge) = hid_bridge.lock() {
            bridge.reset_decoder();
        }
        return None;
    }

    let mut bridge = hid_bridge.lock().ok()?;
    let scan = bridge.handle_key_at(
        &event.keystroke.key,
        event.keystroke.key_char.as_deref(),
        Instant::now(),
    )?;
    // Drain the single-event queue immediately so desktop session memory stays bounded.
    let _ = bridge.drain_scan_events();
    Some(scan.code)
}
