//! Reusable table pagination state and footer bar (`F22`).
//!
//! Defaults to **20 items per page** and allows switching between `20`, `50`, and `100`.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Div, ElementId, ParentElement, Styled, Window, div, px};

/// Shared callback emitted when the user changes page size (`20`, `50`, or `100`) on any table.
pub type PageSizeChangeHandler = Arc<dyn Fn(usize, &mut Window, &mut App) + Send + Sync>;

use crate::components::button::{ButtonSize, ButtonVariant, render_button};
use crate::components::filter_bar::render_filter_chip;
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::theme::{TYPE_CAPTION, WarehousePalette, tabular_nums};

/// Default rows shown per page across all application tables (`F22`).
pub const DEFAULT_PAGE_SIZE: usize = 20;

/// Supported configurable page sizes.
pub const PAGE_SIZE_OPTIONS: [usize; 3] = [20, 50, 100];

/// Pagination cursor state backed by a 1-based page number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaginationState {
    pub page: usize,
    pub page_size: usize,
}

impl Default for PaginationState {
    fn default() -> Self {
        Self {
            page: 1,
            page_size: DEFAULT_PAGE_SIZE,
        }
    }
}

impl PaginationState {
    #[must_use]
    pub fn new(page_size: usize) -> Self {
        Self {
            page: 1,
            page_size: page_size.max(1),
        }
    }

    #[must_use]
    pub fn total_pages(&self, total_items: usize) -> usize {
        let size = self.page_size.max(1);
        total_items.div_ceil(size).max(1)
    }

    #[must_use]
    pub fn clamped_page(&self, total_items: usize) -> usize {
        self.page.clamp(1, self.total_pages(total_items))
    }

    /// Returns the 0-based slice range inside a collection of length `total_items`.
    #[must_use]
    pub fn slice_range(&self, total_items: usize) -> Range<usize> {
        if total_items == 0 {
            return 0..0;
        }
        let size = self.page_size.max(1);
        let page = self.clamped_page(total_items);
        let start = (page - 1).saturating_mul(size).min(total_items);
        let end = start.saturating_add(size).min(total_items);
        start..end
    }

    /// Returns `(from, to)` 1-based bounds for display (`(0, 0)` when empty).
    #[must_use]
    pub fn visible_bounds_1based(&self, total_items: usize) -> (usize, usize) {
        let range = self.slice_range(total_items);
        if range.is_empty() {
            (0, 0)
        } else {
            (range.start + 1, range.end)
        }
    }

    pub fn set_page(&mut self, page: usize, total_items: usize) {
        self.page = page.clamp(1, self.total_pages(total_items));
    }

    pub fn prev_page(&mut self, total_items: usize) {
        let cur = self.clamped_page(total_items);
        self.page = cur.saturating_sub(1).max(1);
    }

    pub fn next_page(&mut self, total_items: usize) {
        let cur = self.clamped_page(total_items);
        self.page = (cur + 1).min(self.total_pages(total_items));
    }

    pub fn set_page_size(&mut self, page_size: usize) {
        self.page_size = page_size.max(1);
        self.page = 1;
    }
}

/// Renders a consistent industrial pagination footer bar with `tabular-nums` counters.
pub fn render_table_pagination(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    state: PaginationState,
    total_items: usize,
    on_page_change: impl Fn(&usize, &mut Window, &mut App) + 'static,
    on_page_size_change: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Div {
    let base_id: ElementId = id.into();
    let total_pages = state.total_pages(total_items);
    let current = state.clamped_page(total_items);
    let (from, to) = state.visible_bounds_1based(total_items);

    let on_page_change = Rc::new(on_page_change);
    let on_prev = Rc::clone(&on_page_change);
    let on_next = on_page_change;
    let on_size = Rc::new(on_page_size_change);

    let mut sizes = div().flex().items_center().gap_1();
    for size in PAGE_SIZE_OPTIONS {
        let cb = Rc::clone(&on_size);
        let chip_id = ElementId::Name(format!("{base_id}-size-{size}").into());
        sizes = sizes.child(render_filter_chip(
            p,
            chip_id,
            None,
            format!("{size}"),
            state.page_size == size,
            move |_, window, cx| cb(&size, window, cx),
        ));
    }

    let prev_id = ElementId::Name(format!("{base_id}-prev").into());
    let next_id = ElementId::Name(format!("{base_id}-next").into());

    div()
        .flex_shrink_0()
        .px_4()
        .py_2p5()
        .border_t_1()
        .border_color(p.border_subtle)
        .bg(p.elevated_bg)
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            div()
                .font_family(FONT_UI)
                .font_features(tabular_nums())
                .text_size(px(TYPE_CAPTION))
                .text_color(p.text_secondary)
                .child(if total_items == 0 {
                    "Mostrando 0 de 0".to_string()
                } else {
                    format!("Mostrando {from}–{to} de {total_items}")
                }),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .text_color(p.text_muted)
                                .child("Por página:"),
                        )
                        .child(sizes),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(render_button(
                            p,
                            prev_id,
                            None,
                            "Anterior",
                            Some(IconName::ArrowLeft),
                            ButtonVariant::Secondary,
                            ButtonSize::Sm,
                            current <= 1,
                            move |_, window, cx| on_prev(&current.saturating_sub(1).max(1), window, cx),
                        ))
                        .child(
                            div()
                                .font_family(FONT_UI)
                                .font_features(tabular_nums())
                                .text_size(px(TYPE_CAPTION))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(p.text_primary)
                                .child(format!("Página {current} / {total_pages}")),
                        )
                        .child(render_button(
                            p,
                            next_id,
                            None,
                            "Siguiente",
                            Some(IconName::ArrowRight),
                            ButtonVariant::Secondary,
                            ButtonSize::Sm,
                            current >= total_pages,
                            move |_, window, cx| on_next(&(current + 1).min(total_pages), window, cx),
                        )),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pagination_handles_empty_single_exact_and_partial_pages() {
        let s = PaginationState::default();
        assert_eq!(s.page_size, 20);
        assert_eq!(s.total_pages(0), 1);
        assert_eq!(s.slice_range(0), 0..0);
        assert_eq!(s.visible_bounds_1based(0), (0, 0));

        assert_eq!(s.total_pages(1), 1);
        assert_eq!(s.slice_range(1), 0..1);
        assert_eq!(s.visible_bounds_1based(1), (1, 1));

        assert_eq!(s.total_pages(20), 1);
        assert_eq!(s.total_pages(40), 2);
        assert_eq!(s.total_pages(41), 3);

        let mut p = PaginationState { page: 99, page_size: 20 };
        assert_eq!(p.clamped_page(41), 3);
        assert_eq!(p.slice_range(41), 40..41);
        assert_eq!(p.visible_bounds_1based(41), (41, 41));

        p.prev_page(41);
        assert_eq!(p.page, 2);
        assert_eq!(p.slice_range(41), 20..40);

        p.set_page_size(50);
        assert_eq!(p.page, 1);
        assert_eq!(p.total_pages(41), 1);

        let edge = PaginationState { page: 0, page_size: 0 };
        assert_eq!(edge.clamped_page(10), 1);
        assert_eq!(edge.slice_range(10), 0..1);

        let max_edge = PaginationState { page: usize::MAX, page_size: usize::MAX };
        assert_eq!(max_edge.clamped_page(5), 1);
        assert_eq!(max_edge.slice_range(5), 0..5);
    }
}
