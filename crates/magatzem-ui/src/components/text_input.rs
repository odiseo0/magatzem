//! Stateful native GPUI text input implementing `EntityInputHandler` (`F02`, `F06`, `F07`, `F11`, `F12`).
//!
//! Uses `gpui::EntityInputHandler` + `window.handle_input` so Windows dead keys (`´`, `~`, `^`)
//! and IME composition flow through `WM_CHAR` -> `replace_text_in_range` without double-inserting
//! accent characters like `Apareci'ó`.
//!
//! Sources:
//! - https://docs.rs/gpui/0.3.0/gpui/trait.EntityInputHandler.html
//! - https://docs.rs/gpui/0.3.0/gpui/struct.ElementInputHandler.html
//! - https://docs.rs/gpui/0.3.0/gpui/struct.Window.html#method.handle_input

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Div, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, FocusHandle, Focusable, GlobalElementId, InteractiveElement,
    IntoElement, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, ParentElement, Pixels, Point, Render, ShapedLine, SharedString,
    StatefulInteractiveElement, Style, Styled, Task, TextAlign, TextRun, UTF16Selection,
    UnderlineStyle, WeakEntity, Window, div, fill, point, px, relative, size,
};

use crate::components::button::{ButtonSize, ButtonVariant, render_button};
use crate::fonts::{FONT_DISPLAY, FONT_UI};
use crate::icons::{IconName, icon};
use crate::theme::{
    QUICK_ACTION_MIN_PX, TYPE_BODY, TYPE_CAPTION, TYPE_SUBHEADING, WarehousePalette, active_palette,
    tabular_nums,
};

const CARET_BLINK_INTERVAL: Duration = Duration::from_millis(530);
const MASK_CHAR: char = '•';
const MASK_CHAR_UTF8_LEN: usize = 3; // '•'.len_utf8()

type ChangeCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type SubmitCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type ClearCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type FocusCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Character filter applied to incoming text (typing, IME commit, and clipboard paste).
#[derive(Clone, Default)]
pub enum InputFilter {
    #[default]
    Any,
    Integer,
    Decimal,
    Code,
    DateIso,
    Custom(Rc<dyn Fn(char) -> bool>),
}

impl InputFilter {
    /// Returns `true` when `ch` is permitted by this filter.
    #[must_use]
    pub fn allows(&self, ch: char) -> bool {
        if ch.is_control() {
            return false;
        }
        match self {
            Self::Any => true,
            Self::Integer => ch.is_ascii_digit(),
            Self::Decimal => ch.is_ascii_digit() || matches!(ch, '.' | ','),
            Self::Code => ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '/'),
            Self::DateIso => ch.is_ascii_digit() || ch == '-',
            Self::Custom(pred) => pred(ch),
        }
    }

    /// Sanitizes raw single-line input text, converting newlines to spaces for [`Self::Any`].
    #[must_use]
    pub fn sanitize(&self, raw: &str) -> String {
        raw.chars()
            .filter_map(|c| {
                let mapped = if matches!(self, Self::Any) && (c == '\r' || c == '\n') {
                    ' '
                } else {
                    c
                };
                self.allows(mapped).then_some(mapped)
            })
            .collect()
    }
}

/// Visual layout style for [`TextInput`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum TextInputStyle {
    #[default]
    Field,
    Inline { min_width_px: f32 },
    Numeric,
    Search { embedded: bool, show_hid_badge: bool },
}

/// Stateful single-line native text input supporting blinking caret, selection, clipboard shortcuts,
/// arrow/Home/End navigation, password masking, and Windows/IME dead-key composition.
pub struct TextInput {
    id: ElementId,
    debug_selector: Option<String>,
    focus_handle: FocusHandle,
    content: String,
    placeholder: SharedString,
    label: Option<SharedString>,
    helper: Option<SharedString>,
    style: TextInputStyle,
    filter: InputFilter,
    max_len: Option<usize>,
    masked: bool,
    disabled: bool,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    last_bounds: Option<Bounds<Pixels>>,
    scroll_offset_x: Pixels,
    is_selecting: bool,
    caret_visible: bool,
    was_focused: bool,
    blink_epoch: u64,
    _blink_task: Option<Task<()>>,
    on_change: Option<ChangeCallback>,
    on_submit: Option<SubmitCallback>,
    on_clear: Option<ClearCallback>,
    on_focus: Option<FocusCallback>,
}

impl TextInput {
    /// Creates a new [`TextInput`] entity state with its own [`FocusHandle`].
    pub fn new(
        id: impl Into<ElementId>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            id: id.into(),
            debug_selector: None,
            focus_handle: cx.focus_handle(),
            content: String::new(),
            placeholder: placeholder.into(),
            label: None,
            helper: None,
            style: TextInputStyle::Field,
            filter: InputFilter::Any,
            max_len: None,
            masked: false,
            disabled: false,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scroll_offset_x: px(0.0),
            is_selecting: false,
            caret_visible: true,
            was_focused: false,
            blink_epoch: 0,
            _blink_task: None,
            on_change: None,
            on_submit: None,
            on_clear: None,
            on_focus: None,
        }
    }

    #[must_use]
    pub fn with_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    #[must_use]
    pub fn with_helper(mut self, helper: impl Into<SharedString>) -> Self {
        self.helper = Some(helper.into());
        self
    }

    #[must_use]
    pub fn with_style(mut self, style: TextInputStyle) -> Self {
        self.style = style;
        self
    }

    #[must_use]
    pub fn with_filter(mut self, filter: InputFilter) -> Self {
        self.filter = filter;
        self
    }

    #[must_use]
    pub fn with_max_len(mut self, max_len: usize) -> Self {
        self.max_len = Some(max_len);
        self
    }

    #[must_use]
    pub fn with_masked(mut self, masked: bool) -> Self {
        self.masked = masked;
        self
    }

    #[must_use]
    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    #[must_use]
    pub fn with_debug_selector(mut self, selector: impl Into<String>) -> Self {
        self.debug_selector = Some(selector.into());
        self
    }

    #[must_use]
    pub fn with_initial_value(mut self, value: impl Into<String>) -> Self {
        let sanitized = self.truncate_to_max_len(&self.filter.sanitize(&value.into()));
        let len = sanitized.len();
        self.content = sanitized;
        self.selected_range = len..len;
        self
    }

    #[must_use]
    pub fn on_change(mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(cb));
        self
    }

    #[must_use]
    pub fn on_submit(mut self, cb: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_submit = Some(Rc::new(cb));
        self
    }

    #[must_use]
    pub fn on_clear(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(cb));
        self
    }

    #[must_use]
    pub fn on_focus(mut self, cb: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_focus = Some(Rc::new(cb));
        self
    }

    /// Returns the current unmasked text value.
    #[must_use]
    pub fn value(&self) -> &str {
        &self.content
    }

    /// Updates the placeholder text shown when the input is empty.
    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    /// Replaces the text value programmatically, clamping caret to the end.
    pub fn set_value(
        &mut self,
        value: impl Into<String>,
        window: Option<&Window>,
        cx: &mut Context<Self>,
    ) {
        let next = self.truncate_to_max_len(&self.filter.sanitize(&value.into()));
        if self.content == next && self.marked_range.is_none() {
            return;
        }
        let end = next.len();
        self.content = next;
        self.selected_range = end..end;
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_offset_x = px(0.0);
        if let Some(w) = window {
            w.notify_text_input_changed(&self.focus_handle);
        }
        cx.notify();
    }

    /// Clears the input value and notifies listeners.
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.content.clear();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.scroll_offset_x = px(0.0);
        self.reset_blink(window, cx);
        window.notify_text_input_changed(&self.focus_handle);
        if let Some(cb) = self.on_change.clone() {
            cb("", window, cx);
        }
        if let Some(cb) = self.on_clear.clone() {
            cb(window, cx);
        }
        cx.notify();
    }

    #[must_use]
    pub fn is_focused(&self, window: &Window) -> bool {
        self.focus_handle.is_focused(window)
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        window.focus(&self.focus_handle, cx);
    }

    /// Selects the entire current text so the next typed character replaces it cleanly.
    pub fn select_all(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.selected_range = 0..self.content.len();
        self.selection_reversed = false;
        if let Some(w) = window {
            self.reset_blink(w, cx);
            w.notify_text_selection_changed(&self.focus_handle);
        }
        cx.notify();
    }

    fn truncate_to_max_len(&self, s: &str) -> String {
        match self.max_len {
            Some(max_chars) => s.chars().take(max_chars).collect(),
            None => s.to_string(),
        }
    }

    fn apply_replacement(&mut self, range: Range<usize>, raw_new_text: &str) {
        let start = clamp_char_boundary(&self.content, range.start.min(range.end));
        let end = clamp_char_boundary(&self.content, range.start.max(range.end));
        let mut sanitized = self.filter.sanitize(raw_new_text);

        if let Some(max_chars) = self.max_len {
            let prefix_chars = self.content[..start].chars().count();
            let suffix_chars = self.content[end..].chars().count();
            let room = max_chars.saturating_sub(prefix_chars + suffix_chars);
            sanitized = sanitized.chars().take(room).collect();
        }

        let mut next = String::with_capacity(start + sanitized.len() + (self.content.len() - end));
        next.push_str(&self.content[..start]);
        next.push_str(&sanitized);
        next.push_str(&self.content[end..]);
        let caret = start + sanitized.len();

        self.content = next;
        self.selected_range = caret..caret;
        self.selection_reversed = false;
        self.marked_range = None;
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn display_text(&self) -> String {
        if self.masked {
            let count = self.content.chars().count();
            std::iter::repeat_n(MASK_CHAR, count).collect()
        } else {
            self.content.clone()
        }
    }

    /// Stops any active caret blink timer (for example, when this input is unmounted/hidden).
    pub fn stop_blink(&mut self) {
        self.was_focused = false;
        self.caret_visible = false;
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        self._blink_task = None;
        self.is_selecting = false;
    }

    fn sync_focus_blink(&mut self, focused: bool, cx: &mut Context<Self>) {
        if focused == self.was_focused {
            return;
        }
        self.was_focused = focused;
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        if focused {
            self.caret_visible = true;
            self.start_blink_loop(self.blink_epoch, cx);
        } else {
            self.caret_visible = false;
            self._blink_task = None;
            self.is_selecting = false;
        }
    }

    fn reset_blink(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.focus_handle.is_focused(window) || !window.is_window_active() {
            return;
        }
        self.caret_visible = true;
        self.blink_epoch = self.blink_epoch.wrapping_add(1);
        self.start_blink_loop(self.blink_epoch, cx);
    }

    fn start_blink_loop(&mut self, epoch: u64, cx: &mut Context<Self>) {
        self._blink_task = Some(cx.spawn(async move |this: WeakEntity<Self>, cx| {
            loop {
                cx.background_executor().timer(CARET_BLINK_INTERVAL).await;
                let keep_going = this.update(cx, |input, cx| {
                    if input.blink_epoch != epoch || !input.was_focused {
                        return false;
                    }
                    input.caret_visible = !input.caret_visible;
                    cx.notify();
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        let clamped = clamp_char_boundary(&self.content, offset);
        self.selected_range = clamped..clamped;
        self.selection_reversed = false;
        self.reset_blink(window, cx);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        let clamped = clamp_char_boundary(&self.content, offset);
        if self.selection_reversed {
            self.selected_range.start = clamped;
        } else {
            self.selected_range.end = clamped;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        self.reset_blink(window, cx);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let (Some(bounds), Some(line)) = (self.last_bounds.as_ref(), self.last_layout.as_ref())
        else {
            return self.content.len();
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        let display_x = position.x - bounds.left() + self.scroll_offset_x;
        let display_idx = line.closest_index_for_x(display_x);
        display_byte_to_content_byte(&self.content, display_idx, self.masked)
    }

    fn copy_selection(&self, cx: &mut Context<Self>) {
        if self.masked || self.selected_range.is_empty() {
            return;
        }
        let selected = &self.content[self.selected_range.clone()];
        cx.write_to_clipboard(ClipboardItem::new_string(selected.to_string()));
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        window.focus(&self.focus_handle, cx);
        if let Some(cb) = self.on_focus.clone() {
            cb(window, cx);
        }
        window.request_virtual_keyboard();
        self.sync_focus_blink(window.is_window_active(), cx);
        cx.stop_propagation();

        if event.click_count >= 2 {
            self.is_selecting = false;
            self.selected_range = 0..self.content.len();
            self.selection_reversed = false;
            window.notify_text_selection_changed(&self.focus_handle);
            cx.notify();
        } else if event.modifiers.shift {
            self.is_selecting = true;
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.is_selecting = true;
            self.move_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    /// Handles ONLY navigation, deletion, clipboard shortcuts, and optional Enter submit.
    /// Printable characters and Windows dead keys intentionally propagate so `WM_CHAR` / IME
    /// composes accented characters via `EntityInputHandler::replace_text_in_range` (`F11`).
    fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let cmd = (mods.control || mods.platform) && !mods.alt;

        if cmd && key.eq_ignore_ascii_case("a") {
            self.selected_range = 0..self.content.len();
            self.selection_reversed = false;
            self.reset_blink(window, cx);
            window.notify_text_selection_changed(&self.focus_handle);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if cmd && key.eq_ignore_ascii_case("c") {
            self.copy_selection(cx);
            cx.stop_propagation();
            return;
        }
        if cmd && key.eq_ignore_ascii_case("x") {
            if !self.masked && !self.selected_range.is_empty() {
                self.copy_selection(cx);
                self.replace_text_in_range(None, "", window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if cmd && key.eq_ignore_ascii_case("v") {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.replace_text_in_range(None, &text, window, cx);
            }
            cx.stop_propagation();
            return;
        }

        match key {
            "left" => {
                if mods.shift {
                    self.select_to(previous_char_boundary(&self.content, self.cursor_offset()), window, cx);
                } else if self.selected_range.is_empty() {
                    self.move_to(previous_char_boundary(&self.content, self.cursor_offset()), window, cx);
                } else {
                    self.move_to(self.selected_range.start, window, cx);
                }
                cx.stop_propagation();
            }
            "right" => {
                if mods.shift {
                    self.select_to(next_char_boundary(&self.content, self.cursor_offset()), window, cx);
                } else if self.selected_range.is_empty() {
                    self.move_to(next_char_boundary(&self.content, self.cursor_offset()), window, cx);
                } else {
                    self.move_to(self.selected_range.end, window, cx);
                }
                cx.stop_propagation();
            }
            "home" => {
                if mods.shift {
                    self.select_to(0, window, cx);
                } else {
                    self.move_to(0, window, cx);
                }
                cx.stop_propagation();
            }
            "end" => {
                let end = self.content.len();
                if mods.shift {
                    self.select_to(end, window, cx);
                } else {
                    self.move_to(end, window, cx);
                }
                cx.stop_propagation();
            }
            "backspace" => {
                if self.selected_range.is_empty() {
                    let prev = previous_char_boundary(&self.content, self.cursor_offset());
                    if prev < self.cursor_offset() {
                        self.selected_range = prev..self.cursor_offset();
                        self.selection_reversed = true;
                        self.replace_text_in_range(None, "", window, cx);
                    }
                } else {
                    self.replace_text_in_range(None, "", window, cx);
                }
                cx.stop_propagation();
            }
            "delete" => {
                if self.selected_range.is_empty() {
                    let next = next_char_boundary(&self.content, self.cursor_offset());
                    if next > self.cursor_offset() {
                        self.selected_range = self.cursor_offset()..next;
                        self.selection_reversed = false;
                        self.replace_text_in_range(None, "", window, cx);
                    }
                } else {
                    self.replace_text_in_range(None, "", window, cx);
                }
                cx.stop_propagation();
            }
            "enter" => {
                if let Some(cb) = self.on_submit.clone() {
                    let val = self.content.clone();
                    cb(&val, window, cx);
                    cx.stop_propagation();
                }
            }
            _ => {}
        }
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = range_from_utf16(&self.content, &range_utf16);
        actual_range.replace(range_to_utf16(&self.content, &range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: range_to_utf16(&self.content, &self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = range_from_utf16(&self.content, &range_utf16);
        self.selection_reversed = false;
        self.reset_blink(window, cx);
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|r| range_to_utf16(&self.content, r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        // Single-line inputs ignore bare Enter/newline commits so simulated IME Enter
        // or Windows WM_CHAR '\r' never turns into a trailing space.
        if !new_text.is_empty() && new_text.chars().all(|c| c == '\r' || c == '\n') {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|r| range_from_utf16(&self.content, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        self.apply_replacement(range, new_text);
        self.reset_blink(window, cx);
        window.notify_text_input_changed(&self.focus_handle);
        if let Some(cb) = self.on_change.clone() {
            let val = self.content.clone();
            cb(&val, window, cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.disabled {
            return;
        }
        // Single-line inputs ignore bare Enter/newline commits so simulated IME Enter
        // or Windows WM_CHAR '\r' never turns into a trailing space.
        if !new_text.is_empty() && new_text.chars().all(|c| c == '\r' || c == '\n') {
            return;
        }
        let range = range_utf16
            .as_ref()
            .map(|r| range_from_utf16(&self.content, r))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone());

        let start = clamp_char_boundary(&self.content, range.start.min(range.end));
        self.apply_replacement(range, new_text);
        let inserted_end = self.selected_range.end;

        if inserted_end > start {
            self.marked_range = Some(start..inserted_end);
        } else {
            self.marked_range = None;
        }

        if let Some(sel) = new_selected_range_utf16 {
            let start_utf16 = offset_to_utf16(&self.content, start);
            let inserted_utf16 = self.content[start..inserted_end].encode_utf16().count();
            self.selected_range = range_from_utf16(
                &self.content,
                &(start_utf16 + sel.start.min(inserted_utf16)
                    ..start_utf16 + sel.end.min(inserted_utf16)),
            );
        }
        self.selection_reversed = false;
        self.reset_blink(window, cx);
        window.notify_text_input_changed(&self.focus_handle);
        if let Some(cb) = self.on_change.clone() {
            let val = self.content.clone();
            cb(&val, window, cx);
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text.as_ref() != self.display_text() {
            return None;
        }
        let range = range_from_utf16(&self.content, &range_utf16);
        let start_d = content_byte_to_display_byte(&self.content, range.start, self.masked);
        let end_d = content_byte_to_display_byte(&self.content, range.end, self.masked);
        Some(Bounds::from_corners(
            point(
                bounds.left() + last_layout.x_for_index(start_d) - self.scroll_offset_x,
                bounds.top(),
            ),
            point(
                bounds.left() + last_layout.x_for_index(end_d) - self.scroll_offset_x,
                bounds.bottom(),
            ),
        ))
    }

    fn selection_bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range_utf16, bounds, window, cx)
            .into_iter()
            .collect()
    }

    fn character_index_for_point(
        &mut self,
        pt: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let line_point = self.last_bounds?.localize(&pt)?;
        let last_layout = self.last_layout.as_ref()?;
        if last_layout.text.as_ref() != self.display_text() {
            return None;
        }
        let display_idx = last_layout.closest_index_for_x(line_point.x + self.scroll_offset_x);
        let content_idx = display_byte_to_content_byte(&self.content, display_idx, self.masked);
        Some(offset_to_utf16(&self.content, content_idx))
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

struct TextInputElement {
    input: Entity<TextInput>,
    palette: WarehousePalette,
}

struct PrepaintState {
    line: Option<ShapedLine>,
    cursor: Option<PaintQuad>,
    selection: Option<PaintQuad>,
    scroll_offset_x: Pixels,
}

impl Element for TextInputElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let is_empty = input.content.is_empty();
        let masked = input.masked;
        let selected_range = input.selected_range.clone();
        let cursor_content = input.cursor_offset();
        let marked_range = input.marked_range.clone();
        let mut scroll_offset_x = input.scroll_offset_x;
        let text_style = window.text_style();
        let p = self.palette;

        let (display_text, text_color): (SharedString, _) = if is_empty {
            (input.placeholder.clone(), p.text_muted.into())
        } else {
            (input.display_text().into(), p.text_primary.into())
        };

        let run = TextRun {
            len: display_text.len(),
            font: text_style.font(),
            color: text_color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };

        let runs = if !is_empty && let Some(mr) = marked_range {
            let mr_start = clamp_char_boundary(&input.content, mr.start.min(mr.end));
            let mr_end = clamp_char_boundary(&input.content, mr.start.max(mr.end));
            let start_d = content_byte_to_display_byte(&input.content, mr_start, masked);
            let end_d = content_byte_to_display_byte(&input.content, mr_end, masked);
            vec![
                TextRun {
                    len: start_d,
                    ..run.clone()
                },
                TextRun {
                    len: end_d.saturating_sub(start_d),
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len().saturating_sub(end_d),
                    ..run
                },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect()
        } else {
            vec![run]
        };

        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(display_text, font_size, &runs, None);

        let visible_width = (bounds.right() - bounds.left()).max(px(1.0));
        let cursor_display = if is_empty {
            0
        } else {
            content_byte_to_display_byte(&input.content, cursor_content, masked)
        };
        let cursor_x = if is_empty {
            px(0.0)
        } else {
            line.x_for_index(cursor_display)
        };

        // Clamp scroll offset after deletions so text never remains stranded off-screen to the left,
        // then keep the active caret inside the visible horizontal viewport.
        let caret_margin = px(4.0);
        let max_scroll = (line.width() - visible_width + caret_margin).max(px(0.0));
        scroll_offset_x = scroll_offset_x.clamp(px(0.0), max_scroll);
        if cursor_x - scroll_offset_x > visible_width - caret_margin {
            scroll_offset_x = (cursor_x - visible_width + caret_margin).clamp(px(0.0), max_scroll);
        } else if cursor_x - scroll_offset_x < px(0.0) {
            scroll_offset_x = cursor_x.clamp(px(0.0), max_scroll);
        }

        let (selection, cursor) = if selected_range.is_empty() || is_empty {
            (
                None,
                Some(fill(
                    Bounds::new(
                        point(bounds.left() + cursor_x - scroll_offset_x, bounds.top() + px(2.0)),
                        size(px(2.0), (bounds.bottom() - bounds.top() - px(4.0)).max(px(12.0))),
                    ),
                    p.accent_bg,
                )),
            )
        } else {
            let sel_start_d = content_byte_to_display_byte(&input.content, selected_range.start, masked);
            let sel_end_d = content_byte_to_display_byte(&input.content, selected_range.end, masked);
            let left_x = bounds.left() + line.x_for_index(sel_start_d) - scroll_offset_x;
            let right_x = bounds.left() + line.x_for_index(sel_end_d) - scroll_offset_x;
            (
                Some(fill(
                    Bounds::from_corners(point(left_x, bounds.top()), point(right_x, bounds.bottom())),
                    p.accent_soft_bg,
                )),
                None,
            )
        };

        PrepaintState {
            line: Some(line),
            cursor,
            selection,
            scroll_offset_x,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (focus_handle, caret_visible) = {
            let input = self.input.read(cx);
            (input.focus_handle.clone(), input.caret_visible)
        };
        let focused = focus_handle.is_focused(window);
        let show_caret = focused && window.is_window_active() && caret_visible;
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let line = prepaint.line.take().unwrap();
        let origin = point(bounds.origin.x - prepaint.scroll_offset_x, bounds.origin.y);
        let selection = prepaint.selection.take();
        let cursor = prepaint.cursor.take();
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            if let Some(sel) = selection {
                window.paint_quad(sel);
            }
            let _ = line.paint(origin, window.line_height(), TextAlign::Left, None, window, cx);
            if show_caret && let Some(c) = cursor {
                window.paint_quad(c);
            }
        });

        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scroll_offset_x = prepaint.scroll_offset_x;
        });
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = active_palette(cx);
        let focused = self.focus_handle.is_focused(window);
        self.sync_focus_blink(focused && window.is_window_active(), cx);

        let border = if focused {
            p.border_active
        } else {
            p.border_subtle
        };

        let text_el = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .child(TextInputElement {
                input: cx.entity(),
                palette: p,
            });

        let mut box_el = div()
            .id(self.id.clone())
            .key_context("TextInput")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .flex()
            .items_center()
            .gap_2()
            .bg(p.surface_bg)
            .overflow_hidden()
            .when(!self.disabled, |el| el.cursor(CursorStyle::IBeam))
            .when(self.disabled, |el| el.opacity(0.6));

        if let Some(sel) = self.debug_selector.clone() {
            box_el = box_el.debug_selector(move || sel.clone());
        }

        match self.style {
            TextInputStyle::Field => {
                let inner = box_el
                    .w_full()
                    .min_w(px(140.0))
                    .min_h(px(QUICK_ACTION_MIN_PX))
                    .px_3()
                    .py_1p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(border)
                    .font_family(FONT_UI)
                    .font_features(tabular_nums())
                    .text_size(px(TYPE_BODY))
                    .line_height(px(24.0))
                    .hover(move |s| {
                        if focused {
                            s
                        } else {
                            s.border_color(p.border_strong)
                        }
                    })
                    .child(text_el);

                let ring_wrap = div()
                    .p(px(1.0))
                    .rounded_sm()
                    .when(focused, |el| el.bg(p.accent_soft_bg))
                    .child(inner);

                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .when_some(self.label.clone(), |col, lbl| {
                        col.child(
                            div()
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(16.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(if focused {
                                    p.accent_soft_fg
                                } else {
                                    p.text_secondary
                                })
                                .child(lbl),
                        )
                    })
                    .child(ring_wrap)
                    .when_some(self.helper.clone(), |col, help| {
                        col.child(
                            div()
                                .max_w(px(520.0))
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(20.0))
                                .text_color(p.text_muted)
                                .child(help),
                        )
                    })
                    .into_any_element()
            }
            TextInputStyle::Inline { min_width_px } => {
                let inner = box_el
                    .min_w(px(min_width_px))
                    .min_h(px(QUICK_ACTION_MIN_PX))
                    .px_2p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(border)
                    .font_family(FONT_UI)
                    .font_features(tabular_nums())
                    .text_size(px(TYPE_BODY))
                    .line_height(px(24.0))
                    .hover(move |s| {
                        if focused {
                            s
                        } else {
                            s.border_color(p.border_strong)
                        }
                    })
                    .child(text_el);

                div()
                    .p(px(1.0))
                    .rounded_sm()
                    .when(focused, |el| el.bg(p.accent_soft_bg))
                    .child(inner)
                    .into_any_element()
            }
            TextInputStyle::Numeric => {
                let inner = box_el
                    .min_w(px(76.0))
                    .min_h(px(QUICK_ACTION_MIN_PX))
                    .px_2p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(border)
                    .font_family(FONT_DISPLAY)
                    .font_features(tabular_nums())
                    .text_size(px(TYPE_SUBHEADING))
                    .line_height(px(24.0))
                    .font_weight(gpui::FontWeight::BOLD)
                    .hover(move |s| {
                        if focused {
                            s
                        } else {
                            s.border_color(p.border_strong)
                        }
                    })
                    .child(text_el);

                div()
                    .flex_shrink_0()
                    .p(px(1.0))
                    .rounded_sm()
                    .when(focused, |el| el.bg(p.accent_soft_bg))
                    .child(inner)
                    .into_any_element()
            }
            TextInputStyle::Search {
                embedded,
                show_hid_badge,
            } => {
                let clear_id = ElementId::Name(format!("{}-clear", self.id).into());
                let is_empty = self.content.is_empty();
                let mut bar = box_el
                    .flex_shrink_0()
                    .min_h(px(44.0))
                    .px_3()
                    .py_1()
                    .font_family(FONT_UI)
                    .text_size(px(TYPE_BODY))
                    .line_height(px(24.0))
                    .child(icon(
                        IconName::MagnifyingGlass,
                        16.0,
                        if focused { p.accent_bg } else { p.text_muted },
                    ))
                    .child(text_el)
                    .when(show_hid_badge, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px_2()
                                .py_0p5()
                                .rounded_xs()
                                .border_1()
                                .border_color(p.border_subtle)
                                .bg(p.elevated_bg)
                                .font_family(FONT_UI)
                                .text_size(px(TYPE_CAPTION))
                                .line_height(px(16.0))
                                .text_color(p.text_muted)
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(icon(IconName::Barcode, 12.0, p.text_muted))
                                .child("HID"),
                        )
                    })
                    .when(!is_empty, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(render_button(
                                    p,
                                    clear_id,
                                    None,
                                    "Limpiar",
                                    Some(IconName::X),
                                    ButtonVariant::Secondary,
                                    ButtonSize::Sm,
                                    false,
                                    cx.listener(|this, _, window, cx| {
                                        this.clear(window, cx);
                                    }),
                                )),
                        )
                    });

                bar = if embedded {
                    bar.border_b_2().border_color(if focused {
                        p.border_active
                    } else {
                        p.surface_bg
                    })
                } else {
                    bar.rounded_sm()
                        .border_1()
                        .border_color(border)
                        .hover(move |s| {
                            if focused {
                                s
                            } else {
                                s.border_color(p.border_strong)
                            }
                        })
                };

                bar.into_any_element()
            }
        }
    }
}

/// Renders read-only metadata text with a one-click copy button (`F07`).
pub fn render_copyable_text(
    p: WarehousePalette,
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    on_copied: impl Fn(&str, &mut Window, &mut App) + 'static,
) -> Div {
    let text_shared: SharedString = text.into();
    let copy_val = text_shared.to_string();
    let base_id = id.into();
    let copy_sel = format!("{base_id}-copy");
    let btn_id = ElementId::Name(copy_sel.clone().into());
    let can_copy = !copy_val.trim().is_empty();

    div()
        .flex()
        .items_center()
        .gap_1p5()
        .min_w_0()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(FONT_UI)
                .font_features(tabular_nums())
                .text_size(px(TYPE_CAPTION))
                .line_height(px(20.0))
                .text_color(p.text_primary)
                .child(text_shared),
        )
        .when(can_copy, |row| {
            row.child(
                div()
                    .id(btn_id)
                    .debug_selector(move || copy_sel.clone())
                    .flex_shrink_0()
                    .min_w(px(28.0))
                    .min_h(px(28.0))
                    .px_1p5()
                    .rounded_sm()
                    .border_1()
                    .border_color(p.border_subtle)
                    .bg(p.surface_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.elevated_bg).border_color(p.border_strong))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                        on_copied(&copy_val, window, cx);
                    })
                    .child(icon(IconName::Copy, 14.0, p.text_secondary)),
            )
        })
}

/// Clamps `offset` downward to a valid UTF-8 character boundary in `s`.
#[must_use]
pub fn clamp_char_boundary(s: &str, offset: usize) -> usize {
    let mut i = offset.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

/// Returns the UTF-8 byte index of the previous character boundary before `offset`.
#[must_use]
pub fn previous_char_boundary(s: &str, offset: usize) -> usize {
    let cur = clamp_char_boundary(s, offset);
    if cur == 0 {
        return 0;
    }
    s[..cur]
        .char_indices()
        .next_back()
        .map_or(0, |(idx, _)| idx)
}

/// Returns the UTF-8 byte index of the next character boundary after `offset`.
#[must_use]
pub fn next_char_boundary(s: &str, offset: usize) -> usize {
    let cur = clamp_char_boundary(s, offset);
    if cur >= s.len() {
        return s.len();
    }
    s[cur..]
        .chars()
        .next()
        .map_or(s.len(), |ch| cur + ch.len_utf8())
}

/// Converts a UTF-16 code unit offset into a UTF-8 byte offset within `s`.
#[must_use]
pub fn offset_from_utf16(s: &str, utf16_offset: usize) -> usize {
    let mut utf8 = 0;
    let mut utf16 = 0;
    for ch in s.chars() {
        if utf16 >= utf16_offset {
            break;
        }
        utf16 += ch.len_utf16();
        utf8 += ch.len_utf8();
    }
    utf8
}

/// Converts a UTF-8 byte offset into a UTF-16 code unit offset within `s`.
#[must_use]
pub fn offset_to_utf16(s: &str, utf8_offset: usize) -> usize {
    let clamped = clamp_char_boundary(s, utf8_offset);
    let mut utf16 = 0;
    let mut utf8 = 0;
    for ch in s.chars() {
        if utf8 >= clamped {
            break;
        }
        utf8 += ch.len_utf8();
        utf16 += ch.len_utf16();
    }
    utf16
}

fn range_to_utf16(s: &str, range: &Range<usize>) -> Range<usize> {
    offset_to_utf16(s, range.start)..offset_to_utf16(s, range.end)
}

fn range_from_utf16(s: &str, range: &Range<usize>) -> Range<usize> {
    offset_from_utf16(s, range.start)..offset_from_utf16(s, range.end)
}

/// Maps a UTF-8 byte index in `content` to the corresponding byte index in display text (masked bullets if `masked`).
#[must_use]
pub fn content_byte_to_display_byte(content: &str, offset: usize, masked: bool) -> usize {
    let clamped = clamp_char_boundary(content, offset);
    if !masked {
        return clamped;
    }
    content[..clamped].chars().count() * MASK_CHAR_UTF8_LEN
}

/// Maps a UTF-8 byte index in display text back to the corresponding byte index in `content`.
#[must_use]
pub fn display_byte_to_content_byte(content: &str, display_offset: usize, masked: bool) -> usize {
    if !masked {
        return clamp_char_boundary(content, display_offset);
    }
    let char_idx = display_offset / MASK_CHAR_UTF8_LEN;
    content
        .char_indices()
        .nth(char_idx)
        .map_or(content.len(), |(idx, _)| idx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_filters_sanitize_as_expected() {
        assert_eq!(InputFilter::Any.sanitize("Apareció\nña"), "Apareció ña");
        assert_eq!(InputFilter::Integer.sanitize("12a3-4"), "1234");
        assert_eq!(InputFilter::Decimal.sanitize("$12,50x"), "12,50");
        assert_eq!(InputFilter::Code.sanitize("P03-E06 N03!"), "P03-E06N03");
        assert_eq!(InputFilter::DateIso.sanitize("2027-06/30a"), "2027-0630");
    }

    #[test]
    fn utf8_and_utf16_offsets_handle_spanish_accents_and_emoji() {
        let s = "Apareció 📦";
        assert_eq!(offset_to_utf16(s, s.len()), s.encode_utf16().count());
        assert_eq!(offset_from_utf16(s, s.encode_utf16().count()), s.len());

        let o_pos = s.find('ó').unwrap();
        let u16 = offset_to_utf16(s, o_pos);
        assert_eq!(offset_from_utf16(s, u16), o_pos);
        assert_eq!(next_char_boundary(s, o_pos), o_pos + 'ó'.len_utf8());
        assert_eq!(previous_char_boundary(s, o_pos + 'ó'.len_utf8()), o_pos);
    }

    #[test]
    fn masked_bullet_mapping_round_trips_multibyte_chars() {
        let secret = "claveñ1";
        for (byte_idx, _) in secret.char_indices() {
            let disp = content_byte_to_display_byte(secret, byte_idx, true);
            assert_eq!(display_byte_to_content_byte(secret, disp, true), byte_idx);
        }
        let end_disp = content_byte_to_display_byte(secret, secret.len(), true);
        assert_eq!(end_disp, secret.chars().count() * MASK_CHAR_UTF8_LEN);
        assert_eq!(display_byte_to_content_byte(secret, end_disp, true), secret.len());
    }

    #[gpui::test]
    async fn entity_input_handler_composes_spanish_accents_and_ime_mark_replace(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::RefCell;
        use gpui::{AppContext, Keystroke, Modifiers, VisualTestContext};

        let changes: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let changes_cb = Rc::clone(&changes);

        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    cx.new(|cx| {
                        TextInput::new("test-ime", "Notas...", cx).on_change(move |val, _, _| {
                            changes_cb.borrow_mut().push(val.to_string());
                        })
                    })
                })
            })
            .await
            .unwrap();

        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let input = window.root(&mut cx).unwrap();

        input.update_in(&mut cx, |inp, window, cx| {
            inp.focus(window, cx);
            inp.replace_text_in_range(None, "Apareci", window, cx);
            // Simulate Windows IME dead-key composition (marked preedit then commit "ó").
            inp.replace_and_mark_text_in_range(None, "´", None, window, cx);
            assert!(inp.marked_text_range(window, cx).is_some());
            inp.replace_text_in_range(None, "ó ñandú", window, cx);
            assert!(inp.marked_text_range(window, cx).is_none());
            assert_eq!(inp.value(), "Apareció ñandú");

            let mut actual = None;
            let got = inp.text_for_range(0..8, &mut actual, window, cx);
            assert_eq!(got.as_deref(), Some("Apareció"));
            assert_eq!(actual, Some(0..8));

            let sel = inp.selected_text_range(false, window, cx).unwrap();
            let expected_u16 = "Apareció ñandú".encode_utf16().count();
            assert_eq!(sel.range, expected_u16..expected_u16);
        });

        assert_eq!(
            changes.borrow().last().map(String::as_str),
            Some("Apareció ñandú")
        );

        // Printable keydown alone must NOT stop propagation or mutate buffer twice.
        let ev = KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers::none(),
                key: "a".into(),
                key_char: Some("a".into()),
            },
            is_held: false,
            prefer_character_input: true,
        };
        input.update_in(&mut cx, |inp, window, cx| {
            inp.on_key_down(&ev, window, cx);
            assert_eq!(inp.value(), "Apareció ñandú");
        });
    }

    #[gpui::test]
    async fn keyboard_navigation_selection_clipboard_and_enter(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        use gpui::{AppContext, Keystroke, Modifiers, VisualTestContext};

        let submitted: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let submitted_cb = Rc::clone(&submitted);

        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    cx.new(|cx| {
                        TextInput::new("test-nav", "Escribe...", cx)
                            .with_initial_value("Hola")
                            .on_submit(move |val, _, _| {
                                *submitted_cb.borrow_mut() = Some(val.to_string());
                            })
                    })
                })
            })
            .await
            .unwrap();

        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let input = window.root(&mut cx).unwrap();

        let send_key = |inp: &mut TextInput,
                        key: &str,
                        modifiers: Modifiers,
                        window: &mut Window,
                        cx: &mut Context<TextInput>| {
            let ev = KeyDownEvent {
                keystroke: Keystroke {
                    modifiers,
                    key: key.into(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            };
            inp.on_key_down(&ev, window, cx);
        };

        input.update_in(&mut cx, |inp, window, cx| {
            inp.focus(window, cx);
            send_key(inp, "left", Modifiers::none(), window, cx);
            inp.replace_text_in_range(None, "X", window, cx);
            assert_eq!(inp.value(), "HolXa");

            send_key(inp, "backspace", Modifiers::none(), window, cx);
            assert_eq!(inp.value(), "Hola");

            send_key(inp, "delete", Modifiers::none(), window, cx);
            assert_eq!(inp.value(), "Hol");

            send_key(inp, "home", Modifiers::none(), window, cx);
            inp.replace_text_in_range(None, "!", window, cx);
            assert_eq!(inp.value(), "!Hol");

            send_key(inp, "end", Modifiers::none(), window, cx);
            inp.replace_text_in_range(None, "a", window, cx);
            assert_eq!(inp.value(), "!Hola");

            send_key(inp, "left", Modifiers::shift(), window, cx);
            send_key(inp, "c", Modifiers::control(), window, cx);
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
                Some("a")
            );

            send_key(inp, "a", Modifiers::control(), window, cx);
            send_key(inp, "x", Modifiers::control(), window, cx);
            assert_eq!(inp.value(), "");
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
                Some("!Hola")
            );

            send_key(inp, "v", Modifiers::control(), window, cx);
            assert_eq!(inp.value(), "!Hola");

            send_key(inp, "enter", Modifiers::none(), window, cx);
        });

        assert_eq!(submitted.borrow().as_deref(), Some("!Hola"));
    }

    #[gpui::test]
    async fn password_masking_blocks_copy_and_cut_and_filter_enforces_max_len(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{AppContext, Keystroke, Modifiers, VisualTestContext};

        let window = cx
            .update(|cx| {
                cx.open_window(Default::default(), |_, cx| {
                    cx.new(|cx| {
                        TextInput::new("test-secret", "Contraseña...", cx)
                            .with_masked(true)
                            .with_initial_value("secreto123")
                    })
                })
            })
            .await
            .unwrap();

        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let input = window.root(&mut cx).unwrap();

        input.update_in(&mut cx, |inp, window, cx| {
            inp.focus(window, cx);
            cx.write_to_clipboard(ClipboardItem::new_string("sentinel".into()));
            let select_all = KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::control(),
                    key: "a".into(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            };
            let copy = KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::control(),
                    key: "c".into(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            };
            let cut = KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::control(),
                    key: "x".into(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            };
            inp.on_key_down(&select_all, window, cx);
            inp.on_key_down(&copy, window, cx);
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
                Some("sentinel")
            );
            inp.on_key_down(&cut, window, cx);
            assert_eq!(inp.value(), "secreto123");
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
                Some("sentinel")
            );
        });

        let num_input = cx.update(|window, cx| {
            let num = cx.new(|cx| {
                TextInput::new("test-num", "0", cx)
                    .with_filter(InputFilter::Integer)
                    .with_max_len(4)
            });
            num.update(cx, |inp, cx| {
                inp.replace_text_in_range(None, "12ab3456", window, cx);
                assert_eq!(inp.value(), "1234");
            });
            num
        });
        assert_eq!(num_input.read_with(&cx, |n, _| n.value().to_string()), "1234");
    }
}
