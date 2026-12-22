use std::collections::HashSet;
use std::path::Path;

use gpui::prelude::FluentBuilder;
use gpui::{
    Context, ElementId, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use magatzem_core::{ApiErrorCode, OutboxStatus};
use uuid::Uuid;

use crate::components::{
    ButtonSize, ButtonVariant, PaginationState, StatusTone, render_button, render_section_panel,
    render_status_badge, render_table_pagination, render_tech_tag,
};
use crate::dashboard::{DailyDashboardView, StatusBadge};
use crate::fonts::FONT_UI;
use crate::icons::IconName;
use crate::theme::{TYPE_BODY, TYPE_CAPTION, WarehousePalette, tabular_nums};

/// View model representing one conflicted or rejected `sync_outbox` operation in «Por revisar».
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReviewViewModel {
    pub operation_id: Uuid,
    pub action: String,
    pub entity_type: String,
    pub entity_id: String,
    pub status: OutboxStatus,
    pub error_code: Option<ApiErrorCode>,
    pub error_message: Option<String>,
    pub attempts: i64,
    pub created_at: String,
    pub has_dependents: bool,
}

/// View model representing a failed local media upload in `media_cache_queue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedMediaViewModel {
    pub media_id: Uuid,
    pub purpose_label: String,
    pub local_path: String,
    pub byte_size: i64,
    pub last_error: Option<String>,
    pub updated_at: String,
}

/// Operator request to discard a conflicted/rejected outbox operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictDiscardRequest {
    pub operation_id: Uuid,
    pub cascade_dependents: bool,
}

/// Maps a server error code and outbox status to an icon + Spanish text indicator (never color alone).
#[must_use]
pub const fn conflict_badge(error_code: Option<ApiErrorCode>, status: OutboxStatus) -> StatusBadge {
    match error_code {
        Some(ApiErrorCode::InsufficientStock) => StatusBadge {
            icon: "✕",
            label: "Saldo insuficiente",
        },
        Some(ApiErrorCode::VersionConflict) => StatusBadge {
            icon: "⚠",
            label: "Versión desactualizada",
        },
        Some(ApiErrorCode::ForbiddenPermission) => StatusBadge {
            icon: "⊘",
            label: "Sin permiso",
        },
        Some(ApiErrorCode::BatchRequiredForPositiveAdjustment) => StatusBadge {
            icon: "⚠",
            label: "Lote requerido",
        },
        Some(ApiErrorCode::MediaNotConfirmed) => StatusBadge {
            icon: "⚠",
            label: "Medio pendiente",
        },
        Some(ApiErrorCode::ValidationError) => StatusBadge {
            icon: "⚠",
            label: "Datos inválidos",
        },
        Some(ApiErrorCode::ExpiredBatchBlocked) => StatusBadge {
            icon: "✕",
            label: "Lote vencido",
        },
        Some(ApiErrorCode::QuarantinedBatchBlocked) => StatusBadge {
            icon: "⊘",
            label: "Lote en cuarentena",
        },
        Some(ApiErrorCode::NotFound) => StatusBadge {
            icon: "⊘",
            label: "No encontrado",
        },
        Some(ApiErrorCode::InternalError) => StatusBadge {
            icon: "✕",
            label: "Error del servidor",
        },
        Some(_) | None => match status {
            OutboxStatus::Rejected => StatusBadge {
                icon: "⊘",
                label: "Rechazado",
            },
            _ => StatusBadge {
                icon: "⚠",
                label: "Conflicto",
            },
        },
    }
}

fn conflict_icon_and_tone(
    error_code: Option<ApiErrorCode>,
    status: OutboxStatus,
) -> (IconName, StatusTone) {
    match error_code {
        Some(ApiErrorCode::InsufficientStock)
        | Some(ApiErrorCode::ExpiredBatchBlocked)
        | Some(ApiErrorCode::InternalError) => (IconName::XCircle, StatusTone::Critical),
        Some(ApiErrorCode::ForbiddenPermission)
        | Some(ApiErrorCode::QuarantinedBatchBlocked)
        | Some(ApiErrorCode::NotFound) => (IconName::ShieldWarning, StatusTone::Critical),
        _ if status == OutboxStatus::Rejected => (IconName::XCircle, StatusTone::Critical),
        _ => (IconName::Warning, StatusTone::Warning),
    }
}

/// Non-color-alone indicator for failed Garage S3 uploads (`media_cache_queue`).
#[must_use]
pub const fn failed_media_badge() -> StatusBadge {
    StatusBadge {
        icon: "✕",
        label: "Error de subida",
    }
}

/// Formats a byte size cleanly for operator review (always rendered with `tabular-nums`).
#[must_use]
pub fn format_bytes_es(bytes: i64) -> String {
    if bytes <= 0 {
        return "0 B".to_string();
    }
    let b = bytes as u64;
    if b < 1024 {
        format!("{b} B")
    } else if b < 1024 * 1024 {
        format!("{:.1} KB", b as f64 / 1024.0)
    } else {
        format!("{:.1} MB", b as f64 / (1024.0 * 1024.0))
    }
}

fn action_label_es(action: &str) -> &str {
    match action {
        "RecordMovement" => "Movimiento de stock",
        "CreateItem" => "Alta de artículo",
        "UpdateItem" => "Edición de artículo",
        "CreateCategory" => "Alta de categoría",
        "UpdateCategory" | "RenameCategory" => "Edición de categoría",
        "CreateLocation" => "Alta de ubicación",
        "UpdateLocation" => "Edición de ubicación",
        "CreateSupplier" => "Alta de proveedor",
        "UpdateSupplier" => "Edición de proveedor",
        "CreateIncident" => "Registro de incidencia",
        "ResolveIncident" => "Cierre de incidencia",
        "CompleteCycleCount" => "Conteo cíclico",
        "CreateRestockOrder" | "UpsertRestockOrder" => "Pedido de reposición",
        "SendRestockOrder" => "Envío de reposición",
        "ReceiveRestockOrder" => "Recepción de reposición",
        "CancelRestockOrder" => "Cancelación de reposición",
        "ApplyStarterTemplate" => "Plantilla de catálogo",
        "RegisterRfidTag" => "Alta de etiqueta RFID",
        "UpdateRfidTag" => "Edición de etiqueta RFID",
        "TransitionBatchStatus" | "QuarantineBatch" | "ReleaseBatch" => "Estado de lote",
        _ => action,
    }
}

fn entity_type_label_es(entity_type: &str) -> &str {
    match entity_type {
        "item" | "items" => "Artículo",
        "category" | "categories" => "Categoría",
        "location" | "locations" => "Ubicación",
        "supplier" | "suppliers" => "Proveedor",
        "batch" | "batches" => "Lote",
        "stock_balance" | "stock_balances" | "inventory_movement" | "movement" => "Stock",
        "incident" | "incidents" => "Incidencia",
        "cycle_count" | "cycle_counts" => "Conteo",
        "restock_order" | "restock_orders" => "Orden",
        "rfid_tag" | "rfid_tags" => "RFID",
        "workspace" | "workspace_template" => "Almacén",
        _ => entity_type,
    }
}

fn short_id_prefix(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= 13 {
        trimmed.to_string()
    } else {
        let prefix: String = trimmed.chars().take(8).collect();
        format!("{prefix}…")
    }
}

fn file_basename(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string())
}

/// Renders the actionable «Por revisar» reconciliation tray for conflicts and failed media uploads.
#[allow(clippy::too_many_arguments)]
pub fn render_review_panel(
    palette: WarehousePalette,
    pending_review: &[PendingReviewViewModel],
    failed_media: &[FailedMediaViewModel],
    reconciling_ids: &HashSet<Uuid>,
    pagination: PaginationState,
    on_page_change: impl Fn(&usize, &mut gpui::Window, &mut gpui::App) + 'static,
    on_page_size_change: impl Fn(&usize, &mut gpui::Window, &mut gpui::App) + 'static,
    cx: &mut Context<DailyDashboardView>,
) -> impl IntoElement {
    let p = palette;
    let total_entries = pending_review.len() + failed_media.len();
    let range = pagination.slice_range(total_entries);
    let pending_len = pending_review.len();
    let slice_end = range.end;

    let mut rows = div().flex().flex_col();

    for flat_idx in range {
        let is_last = flat_idx + 1 == slice_end;
        if flat_idx < pending_len {
            let entry = &pending_review[flat_idx];
            let op_id = entry.operation_id;
            let is_busy = reconciling_ids.contains(&op_id);
            let badge = conflict_badge(entry.error_code, entry.status);
            let (badge_icon, badge_tone) = conflict_icon_and_tone(entry.error_code, entry.status);
            let detail = entry
                .error_message
                .as_deref()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or("Operación detenida esperando conciliación con el servidor.");
            let action_title = format!(
                "{} · {} ({})",
                action_label_es(&entry.action),
                entity_type_label_es(&entry.entity_type),
                short_id_prefix(&entry.entity_id)
            );
            let meta_line = format!(
                "Intentos: {} · Creada: {}",
                entry.attempts,
                short_timestamp(&entry.created_at)
            );
            let retry_id = format!("review-retry-{op_id}");
            let discard_id = format!("review-discard-{op_id}");
            let cascade = entry.has_dependents;
            let retry_label = if is_busy {
                "Procesando…"
            } else {
                "Reintentar tras actualizar"
            };
            let discard_label = if cascade {
                "Descartar local (cascada)"
            } else {
                "Descartar local"
            };

            rows = rows.child(
                div()
                    .id(ElementId::Name(format!("review-op-{op_id}").into()))
                    .py_3()
                    .when(!is_last, |r| r.border_b_1().border_color(p.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .min_w(px(280.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(render_status_badge(
                                        p,
                                        badge_tone,
                                        badge_icon,
                                        badge.label,
                                    ))
                                    .child(
                                        div()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_BODY))
                                            .line_height(px(24.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(p.text_primary)
                                            .child(action_title),
                                    )
                                    .when(cascade, |hdr| {
                                        hdr.child(render_status_badge(
                                            p,
                                            StatusTone::Warning,
                                            IconName::Warning,
                                            "Con dependientes",
                                        ))
                                    }),
                            )
                            .child(
                                div()
                                    .max_w(px(560.0))
                                    .font_family(FONT_UI)
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_secondary)
                                    .child(detail.to_string()),
                            )
                            .child(
                                div()
                                    .font_family(FONT_UI)
                                    .font_features(tabular_nums())
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_muted)
                                    .child(meta_line),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_4()
                            .child(render_button(
                                p,
                                ElementId::Name(retry_id.clone().into()),
                                Some(retry_id),
                                retry_label,
                                Some(IconName::ArrowsClockwise),
                                ButtonVariant::Ink,
                                ButtonSize::Sm,
                                is_busy,
                                cx.listener(move |this, _, window, cx| {
                                    this.trigger_retry_conflict(op_id, window, cx);
                                }),
                            ))
                            .child(render_button(
                                p,
                                ElementId::Name(discard_id.clone().into()),
                                Some(discard_id),
                                discard_label,
                                Some(IconName::Trash),
                                ButtonVariant::Danger,
                                ButtonSize::Sm,
                                is_busy,
                                cx.listener(move |this, _, window, cx| {
                                    this.trigger_discard_conflict(
                                        ConflictDiscardRequest {
                                            operation_id: op_id,
                                            cascade_dependents: cascade,
                                        },
                                        window,
                                        cx,
                                    );
                                }),
                            )),
                    ),
            );
        } else {
            let media = &failed_media[flat_idx - pending_len];
            let media_id = media.media_id;
            let is_busy = reconciling_ids.contains(&media_id);
            let badge = failed_media_badge();
            let detail = media
                .last_error
                .as_deref()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or("Error al subir archivo multimedia a almacenamiento remoto.");
            let file_label = format!("{} · {}", media.purpose_label, file_basename(&media.local_path));
            let meta_line = format!(
                "Tamaño: {} · Actualizado: {}",
                format_bytes_es(media.byte_size),
                short_timestamp(&media.updated_at)
            );
            let retry_id = format!("review-media-retry-{media_id}");
            let retry_label = if is_busy {
                "Subiendo…"
            } else {
                "Reintentar subida"
            };

            rows = rows.child(
                div()
                    .id(ElementId::Name(format!("review-media-{media_id}").into()))
                    .py_3()
                    .when(!is_last, |r| r.border_b_1().border_color(p.border_subtle))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .min_w(px(280.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_2()
                                    .child(render_status_badge(
                                        p,
                                        StatusTone::Critical,
                                        IconName::XCircle,
                                        badge.label,
                                    ))
                                    .child(
                                        div()
                                            .font_family(FONT_UI)
                                            .text_size(px(TYPE_BODY))
                                            .line_height(px(24.0))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(p.text_primary)
                                            .child(file_label),
                                    ),
                            )
                            .child(
                                div()
                                    .max_w(px(560.0))
                                    .font_family(FONT_UI)
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_secondary)
                                    .child(detail.to_string()),
                            )
                            .child(
                                div()
                                    .font_family(FONT_UI)
                                    .font_features(tabular_nums())
                                    .text_size(px(TYPE_CAPTION))
                                    .line_height(px(20.0))
                                    .text_color(p.text_muted)
                                    .child(meta_line),
                            ),
                    )
                    .child(render_button(
                        p,
                        ElementId::Name(retry_id.clone().into()),
                        Some(retry_id),
                        retry_label,
                        Some(IconName::ArrowsClockwise),
                        ButtonVariant::Ink,
                        ButtonSize::Sm,
                        is_busy,
                        cx.listener(move |this, _, window, cx| {
                            this.trigger_retry_failed_media(media_id, window, cx);
                        }),
                    )),
            );
        }
    }

    let body = div()
        .flex()
        .flex_col()
        .child(rows)
        .child(render_table_pagination(
            p,
            "review-panel-pagination",
            pagination,
            total_entries,
            on_page_change,
            on_page_size_change,
        ))
        .into_any_element();

    render_section_panel(
        p,
        "review-panel",
        Some("review-panel".to_string()),
        "Por revisar — Conciliación requerida",
        Some("Operaciones detenidas por conflicto de stock, versión o subida de medio.".into()),
        Some(render_tech_tag(p, format!("{total_entries} pendiente(s)")).into_any_element()),
        body,
    )
}

fn short_timestamp(ts: &str) -> &str {
    ts.get(..19).unwrap_or(ts)
}
