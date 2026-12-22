pub mod badge;
pub mod batch_intake_modal;
pub mod button;
pub mod combobox;
pub mod filter_bar;
pub mod input;
pub mod kpi;
pub mod modal;
pub mod pagination;
pub mod panel;
pub mod text_input;
pub mod toast;

pub use badge::{StatusTone, render_count_pill, render_status_badge, render_tech_tag};
pub use batch_intake_modal::{BatchIntakeModal, BatchIntakeModalOpenArgs};
pub use button::{ButtonSize, ButtonVariant, render_button, render_stepper_button};
pub use combobox::{ComboboxOption, SearchableCombobox, filter_combobox_options};
pub use filter_bar::{render_filter_chip, render_segmented_tab};
pub use input::{
    is_paste_shortcut, read_clipboard_sanitized, render_embedded_search_bar,
    render_inline_text_input, render_numeric_input, render_search_bar, render_search_bar_plain,
    render_text_field,
};
pub use kpi::{KpiClickHandler, render_kpi_tile};
pub use modal::{render_fixed_height_modal, render_modal};
pub use pagination::{
    DEFAULT_PAGE_SIZE, PAGE_SIZE_OPTIONS, PageSizeChangeHandler, PaginationState,
    render_table_pagination,
};
pub use panel::{
    BannerTone, TableAlign, TableColumn, infer_feedback_tone, render_banner, render_empty_state,
    render_empty_state_with_action, render_feedback_banner, render_page_header,
    render_section_panel, render_section_panel_flush, render_table_columns_header,
    render_table_columns_header_with_inset, render_table_header, render_table_scroll_wrap,
    render_table_shell, table_min_width_px,
};
pub use text_input::{
    InputFilter, TextInput, TextInputStyle, clamp_char_boundary, content_byte_to_display_byte,
    display_byte_to_content_byte, next_char_boundary, offset_from_utf16, offset_to_utf16,
    previous_char_boundary, render_copyable_text,
};
pub use toast::{
    MAX_ACTIVE_TOASTS, ToastItem, ToastSink, ToastStore, ToastTone, emit_toast_deferred,
    infer_toast_tone, normalize_feedback_message, render_toast_stack,
};
