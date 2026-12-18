use std::collections::HashSet;
use std::path::Path;

use gpui::prelude::FluentBuilder;
use gpui::{
    Context, ElementId, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};
use magatzem_core::{ApiErrorCode, OutboxStatus};
use uuid::Uuid;

use crate::dashboard::{DailyDashboardView, StatusBadge};
use crate::theme::{QUICK_ACTION_MIN_PX, WarehousePalette, tabular_nums};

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
        "CreateIncident" => "Registro de incidencia",
        "CompleteCycleCount" => "Conteo cíclico",
        "CreateRestockOrder" => "Pedido de reposición",
        _ => action,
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
pub fn render_review_panel(
    palette: WarehousePalette,
    pending_review: &[PendingReviewViewModel],
    failed_media: &[FailedMediaViewModel],
    reconciling_ids: &HashSet<Uuid>,
    cx: &mut Context<DailyDashboardView>,
) -> impl IntoElement {
    let p = palette;
    let total_entries = pending_review.len() + failed_media.len();

    let mut panel = div()
        .id("review-panel")
        .debug_selector(|| "review-panel".to_string())
        .p_3()
        .rounded_md()
        .border_1()
        .border_color(p.banner_border)
        .bg(p.surface_bg)
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.warning_fg)
                        .child("▲ Por revisar — Conciliación requerida"),
                )
                .child(
                    div()
                        .text_xs()
                        .font_features(tabular_nums())
                        .text_color(p.text_muted)
                        .child(format!("{total_entries} pendiente(s)")),
                ),
        );

    for entry in pending_review {
        let op_id = entry.operation_id;
        let is_busy = reconciling_ids.contains(&op_id);
        let badge = conflict_badge(entry.error_code, entry.status);
        let (badge_bg, badge_fg) = if entry.status == OutboxStatus::Rejected {
            (p.critical_bg, p.critical_fg)
        } else {
            (p.warning_bg, p.warning_fg)
        };
        let detail = entry
            .error_message
            .as_deref()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or("Operación detenida esperando conciliación con el servidor.");
        let action_title = format!(
            "{} · {} ({})",
            action_label_es(&entry.action),
            entry.entity_type,
            short_id_prefix(&entry.entity_id)
        );
        let meta_line = format!(
            "Intentos: {} · Creada: {}",
            entry.attempts,
            short_timestamp(&entry.created_at)
        );
        let retry_id = format!("review-retry-{op_id}");
        let retry_selector = retry_id.clone();
        let discard_id = format!("review-discard-{op_id}");
        let discard_selector = discard_id.clone();
        let cascade = entry.has_dependents;
        let retry_label = if is_busy {
            "Procesando…"
        } else {
            "↻ Reintentar tras actualizar"
        };
        let discard_label = if cascade {
            "Descartar local (cascada)"
        } else {
            "Descartar local"
        };

        panel = panel.child(
            div()
                .id(ElementId::Name(format!("review-op-{op_id}").into()))
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.elevated_bg)
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(badge_bg)
                                        .text_xs()
                                        .text_color(badge_fg)
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(badge.icon)
                                        .child(badge.label),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(action_title),
                                )
                                .when(cascade, |hdr| {
                                    hdr.child(
                                        div()
                                            .px_1p5()
                                            .rounded_sm()
                                            .bg(p.warning_bg)
                                            .text_xs()
                                            .text_color(p.warning_fg)
                                            .child("⛓ Con dependientes"),
                                    )
                                }),
                        )
                        .child(div().text_xs().text_color(p.text_primary).child(detail.to_string()))
                        .child(
                            div()
                                .text_xs()
                                .font_features(tabular_nums())
                                .text_color(p.text_muted)
                                .child(meta_line),
                        ),
                )
                // Hick's Law & Fitts's Law: clear primary Reintentar + separated secondary Descartar (>= 36px).
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .id(ElementId::Name(retry_id.into()))
                                .debug_selector(move || retry_selector.clone())
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .rounded_md()
                                .border_1()
                                .border_color(p.border_active)
                                .bg(p.accent_bg)
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.accent_fg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(!is_busy, |btn| {
                                    btn.cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.trigger_retry_conflict(op_id, window, cx);
                                        }))
                                })
                                .child(retry_label),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(discard_id.into()))
                                .debug_selector(move || discard_selector.clone())
                                .min_h(px(QUICK_ACTION_MIN_PX))
                                .px_3()
                                .rounded_md()
                                .border_1()
                                .border_color(p.banner_border)
                                .bg(p.critical_bg)
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(p.critical_fg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(!is_busy, |btn| {
                                    btn.cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.trigger_discard_conflict(
                                                ConflictDiscardRequest {
                                                    operation_id: op_id,
                                                    cascade_dependents: cascade,
                                                },
                                                window,
                                                cx,
                                            );
                                        }))
                                })
                                .child(discard_label),
                        ),
                ),
        );
    }

    for media in failed_media {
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
        let retry_selector = retry_id.clone();
        let retry_label = if is_busy {
            "Subiendo…"
        } else {
            "↻ Reintentar subida"
        };

        panel = panel.child(
            div()
                .id(ElementId::Name(format!("review-media-{media_id}").into()))
                .px_3()
                .py_2()
                .rounded_md()
                .border_1()
                .border_color(p.border_subtle)
                .bg(p.elevated_bg)
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_sm()
                                        .bg(p.critical_bg)
                                        .text_xs()
                                        .text_color(p.critical_fg)
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(badge.icon)
                                        .child(badge.label),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(file_label),
                                ),
                        )
                        .child(div().text_xs().text_color(p.text_primary).child(detail.to_string()))
                        .child(
                            div()
                                .text_xs()
                                .font_features(tabular_nums())
                                .text_color(p.text_muted)
                                .child(meta_line),
                        ),
                )
                .child(
                    div()
                        .id(ElementId::Name(retry_id.into()))
                        .debug_selector(move || retry_selector.clone())
                        .min_h(px(QUICK_ACTION_MIN_PX))
                        .px_3()
                        .rounded_md()
                        .border_1()
                        .border_color(p.border_active)
                        .bg(p.accent_bg)
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(p.accent_fg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(!is_busy, |btn| {
                            btn.cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.trigger_retry_failed_media(media_id, window, cx);
                                }))
                        })
                        .child(retry_label),
                ),
        );
    }

    panel
}

fn short_timestamp(ts: &str) -> &str {
    ts.get(..19).unwrap_or(ts)
}
