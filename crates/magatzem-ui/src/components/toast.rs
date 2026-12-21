//! Global floating toast notification store and renderer (`F16`, `F28`).
//!
//! Toasts render as a floating bottom-right overlay so status/error messages never shift
//! tables or cards, and empty/whitespace-only messages are strictly ignored (`F15`).

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, Div, ElementId, InteractiveElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::button::{ButtonSize, ButtonVariant, render_button};
use crate::components::panel::{BannerTone, infer_feedback_tone};
use crate::fonts::FONT_UI;
use crate::icons::{IconName, IconWeight, icon_weighted};
use crate::theme::{TYPE_CAPTION, WarehousePalette, tabular_nums};

/// Maximum simultaneously visible floating toasts.
pub const MAX_ACTIVE_TOASTS: usize = 4;

/// Visual severity tone for a floating toast notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastTone {
    const fn icon_name(self) -> IconName {
        match self {
            Self::Info => IconName::Info,
            Self::Success => IconName::CheckCircle,
            Self::Warning => IconName::Warning,
            Self::Error => IconName::XCircle,
        }
    }

    /// Recommended auto-dismiss delay by severity tone.
    #[must_use]
    pub const fn auto_dismiss_duration(self) -> Duration {
        match self {
            Self::Info | Self::Success => Duration::from_secs(4),
            Self::Warning => Duration::from_secs(6),
            Self::Error => Duration::from_secs(8),
        }
    }
}

/// Callback invoked by child views to emit floating toast notifications to the global host.
pub type ToastSink = Arc<dyn Fn(ToastTone, SharedString, &mut App) + Send + Sync>;

/// Infers semantic [`ToastTone`] from a Spanish/domain feedback message.
#[must_use]
pub fn infer_toast_tone(message: &str) -> ToastTone {
    match infer_feedback_tone(message).0 {
        BannerTone::Critical => ToastTone::Error,
        BannerTone::Warning => ToastTone::Warning,
        BannerTone::Ok => ToastTone::Success,
        BannerTone::Info => ToastTone::Info,
    }
}

/// Normalizes optional feedback strings so blank/whitespace messages become `None` (`F15`).
#[must_use]
pub fn normalize_feedback_message(message: Option<SharedString>) -> Option<SharedString> {
    message.and_then(|msg| {
        let trimmed = msg.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(SharedString::from(trimmed.to_string()))
        }
    })
}

/// Emits a non-blank toast through `sink` on the next GPUI defer turn to prevent re-entrancy.
pub fn emit_toast_deferred(
    sink: Option<&ToastSink>,
    tone: ToastTone,
    message: &str,
    cx: &mut App,
) {
    let trimmed = message.trim();
    if trimmed.is_empty() {
        return;
    }
    let Some(sink) = sink else {
        return;
    };
    let sink = Arc::clone(sink);
    let msg: SharedString = trimmed.to_string().into();
    cx.defer(move |cx| {
        sink(tone, msg, cx);
    });
}

/// A single active floating toast item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastItem {
    pub id: u64,
    pub tone: ToastTone,
    pub message: SharedString,
}

/// In-memory queue of floating toast notifications with blank filtering and bounded capacity.
#[derive(Debug, Clone, Default)]
pub struct ToastStore {
    next_id: u64,
    items: Vec<ToastItem>,
}

impl ToastStore {
    /// Creates an empty [`ToastStore`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a non-blank toast message, returning its assigned ID (or existing ID if already active).
    pub fn push(&mut self, tone: ToastTone, message: impl AsRef<str>) -> Option<u64> {
        let trimmed = message.as_ref().trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(idx) = self
            .items
            .iter()
            .position(|t| t.tone == tone && t.message.as_ref() == trimmed)
        {
            let existing = self.items.remove(idx);
            let id = existing.id;
            self.items.push(existing);
            return Some(id);
        }
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let id = self.next_id;
        if self.items.len() >= MAX_ACTIVE_TOASTS {
            self.items.remove(0);
        }
        self.items.push(ToastItem {
            id,
            tone,
            message: trimmed.to_string().into(),
        });
        Some(id)
    }

    /// Dismisses the toast matching `id`, returning `true` if removed.
    pub fn dismiss(&mut self, id: u64) -> bool {
        let before = self.items.len();
        self.items.retain(|t| t.id != id);
        self.items.len() < before
    }

    /// Removes all active toasts.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    #[must_use]
    pub fn items(&self) -> &[ToastItem] {
        &self.items
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Renders the floating bottom-right toast stack (`absolute().bottom_5().right_5()`).
pub fn render_toast_stack(
    p: WarehousePalette,
    toasts: &[ToastItem],
    on_dismiss: impl Fn(u64, &mut Window, &mut App) + 'static,
) -> Div {
    if toasts.iter().all(|t| t.message.trim().is_empty()) {
        return div().hidden();
    }
    let on_dismiss = Rc::new(on_dismiss);
    let mut stack = div()
        .debug_selector(|| "global-toast-stack".to_string())
        .absolute()
        .bottom_5()
        .right_5()
        .w_full()
        .max_w(px(420.0))
        .flex()
        .flex_col()
        .gap_2();

    for toast in toasts {
        if toast.message.trim().is_empty() {
            continue;
        }
        let (bg, fg, border) = match toast.tone {
            ToastTone::Error => (p.critical_bg, p.critical_fg, p.critical_border),
            ToastTone::Warning => (p.warning_bg, p.warning_fg, p.warning_border),
            ToastTone::Success => (p.ok_bg, p.ok_fg, p.ok_border),
            ToastTone::Info => (p.elevated_bg, p.text_primary, p.border_strong),
        };
        let dismiss_cb = Rc::clone(&on_dismiss);
        let toast_id = toast.id;
        let toast_item_id = ElementId::Name(format!("toast-item-{toast_id}").into());
        let close_id = ElementId::Name(format!("toast-dismiss-{toast_id}").into());

        stack = stack.child(
            div()
                .id(toast_item_id)
                .debug_selector(move || format!("toast-item-{toast_id}"))
                .rounded_md()
                .border_1()
                .border_color(border)
                .bg(bg)
                .shadow_lg()
                .overflow_hidden()
                .flex()
                .items_stretch()
                .occlude()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(div().w(px(3.0)).flex_shrink_0().bg(border))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .px_3()
                        .py_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(icon_weighted(
                                    toast.tone.icon_name(),
                                    IconWeight::Bold,
                                    16.0,
                                    fg,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .font_family(FONT_UI)
                                        .font_features(tabular_nums())
                                        .text_size(px(TYPE_CAPTION))
                                        .line_height(px(18.0))
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child(toast.message.clone()),
                                ),
                        )
                        .child(render_button(
                            p,
                            close_id,
                            Some(format!("toast-dismiss-{toast_id}")),
                            "Cerrar",
                            Some(IconName::X),
                            ButtonVariant::Ghost,
                            ButtonSize::Sm,
                            false,
                            move |_, window, cx| dismiss_cb(toast_id, window, cx),
                        )),
                ),
        );
    }

    stack
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_dismiss_durations_scale_with_severity() {
        assert_eq!(ToastTone::Info.auto_dismiss_duration(), Duration::from_secs(4));
        assert_eq!(ToastTone::Success.auto_dismiss_duration(), Duration::from_secs(4));
        assert_eq!(ToastTone::Warning.auto_dismiss_duration(), Duration::from_secs(6));
        assert_eq!(ToastTone::Error.auto_dismiss_duration(), Duration::from_secs(8));
    }

    #[test]
    fn blank_messages_are_ignored() {
        let mut store = ToastStore::new();
        assert_eq!(store.push(ToastTone::Error, ""), None);
        assert_eq!(store.push(ToastTone::Warning, "   \t\n  "), None);
        assert!(store.is_empty());
    }

    #[test]
    fn evicts_oldest_beyond_capacity_and_dismisses_by_id() {
        let mut store = ToastStore::new();
        let id1 = store.push(ToastTone::Info, "Uno").unwrap();
        let id2 = store.push(ToastTone::Success, "Dos").unwrap();
        let id3 = store.push(ToastTone::Warning, "Tres").unwrap();
        let id4 = store.push(ToastTone::Error, "Cuatro").unwrap();
        let id5 = store.push(ToastTone::Success, "Cinco").unwrap();

        assert_eq!(store.items().len(), MAX_ACTIVE_TOASTS);
        assert_eq!(store.items()[0].id, id2);
        assert_eq!(store.items()[3].id, id5);
        assert!(!store.dismiss(id1));
        assert!(store.dismiss(id3));
        assert_eq!(store.items().len(), 3);
        assert_eq!(store.items()[1].id, id4);
    }

    #[test]
    fn infers_toast_tone_and_normalizes_blank_feedback() {
        assert_eq!(
            infer_toast_tone("Ajuste guardado correctamente."),
            ToastTone::Success
        );
        assert_eq!(
            infer_toast_tone("No se pudo guardar el cambio."),
            ToastTone::Error
        );
        assert_eq!(
            infer_toast_tone("Sin conexión con el servidor."),
            ToastTone::Warning
        );
        assert_eq!(
            normalize_feedback_message(Some("   \t\n ".into())),
            None
        );
        assert_eq!(
            normalize_feedback_message(Some("  Mensaje útil  ".into())),
            Some("Mensaje útil".into())
        );
    }

    #[test]
    fn duplicate_active_toast_returns_existing_id_without_stacking() {
        let mut store = ToastStore::new();
        let id1 = store.push(ToastTone::Error, "Error de red").unwrap();
        let id2 = store.push(ToastTone::Error, "  Error de red  ").unwrap();
        let id3 = store.push(ToastTone::Warning, "Error de red").unwrap();

        assert_eq!(id1, id2);
        assert_ne!(id1, id3);
        assert_eq!(store.items().len(), 2);

        // Refreshing the oldest of 4 active toasts moves it to newest so eviction drops id_b instead.
        let mut lru = ToastStore::new();
        let id_a = lru.push(ToastTone::Error, "A").unwrap();
        let id_b = lru.push(ToastTone::Error, "B").unwrap();
        let id_c = lru.push(ToastTone::Error, "C").unwrap();
        let id_d = lru.push(ToastTone::Error, "D").unwrap();
        assert_eq!(lru.push(ToastTone::Error, "A"), Some(id_a));
        let id_e = lru.push(ToastTone::Error, "E").unwrap();
        let ids: Vec<u64> = lru.items().iter().map(|t| t.id).collect();
        assert_eq!(ids, vec![id_c, id_d, id_a, id_e]);
        assert!(!ids.contains(&id_b));
    }
}
