# Task List: P-20261218-04-industrial-ui-overhaul

**Plan:** [plan.md](plan.md)
**Updated:** 2026-12-18

## T01: Documentar DESIGN.md, limpiar DESIGN-RULES.md y registrar plan
**Status:** Done
**Description:** Crear `DESIGN.md` como fuente de verdad industrial, retirar notas heredadas de otro proyecto en `DESIGN-RULES.md` y registrar el plan.
**Acceptance criteria:**
- [x] `DESIGN.md` define tokens Light/Dark, escala 4-en-4, fuentes, Phosphor Icons y componentes.
- [x] `DESIGN-RULES.md` ya no referencia Nightingale/Montserrat/Mulish/azul propio.
**Verification:**
- [x] Manual check: Revisión de enlaces y coherencia entre `DESIGN.md` y `DESIGN-RULES.md`.
**Dependencies:** None
**Files likely touched:** `DESIGN.md`, `DESIGN-RULES.md`, `tasks/P-20261218-04-industrial-ui-overhaul/plan.md`, `tasks/P-20261218-04-industrial-ui-overhaul/todo.md`
**Estimated scope:** S

## T02: Descargar y vendorear fuentes Barlow/IBM Plex Sans e iconos Phosphor SVG
**Status:** Done
**Description:** Descargar pesos 400/500/600/700 de Barlow e IBM Plex Sans junto con sus licencias SIL OFL y los ~40 SVGs Phosphor (`regular` y `bold`) + licencia MIT.
**Acceptance criteria:**
- [x] Los 8 archivos `.ttf` y las 2 licencias OFL existen en `crates/magatzem-ui/assets/fonts/`.
- [x] Todos los SVGs Phosphor (`regular` y `bold`) existen en `crates/magatzem-ui/assets/icons/phosphor/` y son SVGs válidos.
**Verification:**
- [x] Focused check: Validación de tamaño no nulo y cabecera `<svg` / SFNT.
**Dependencies:** T01
**Files likely touched:** `crates/magatzem-ui/assets/**`
**Estimated scope:** S

## T03: Implementar fonts.rs, icons.rs y theme.rs
**Status:** Done
**Description:** Crear el registro embebido de fuentes, el enum tipado `IconName` con `gpui::svg().data(...)` y el motor de tema reactivo `AppTheme` (Light por defecto / Dark conmutable).
**Acceptance criteria:**
- [x] `register_embedded_fonts` carga los 8 `.ttf` sin I/O en caliente.
- [x] `icon` / `icon_weighted` renderizan cualquier `IconName` aplicando `.text_color(color)`.
- [x] `WarehousePalette::light()` y `dark()` más `AppTheme` permiten conmutar tema vía `toggle_theme`.
**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui --lib`
**Dependencies:** T02
**Files likely touched:** `crates/magatzem-ui/src/fonts.rs`, `crates/magatzem-ui/src/icons.rs`, `crates/magatzem-ui/src/theme.rs`
**Estimated scope:** M

## T04: Construir librería de componentes reutilizables
**Status:** Done
**Description:** Implementar primitivos cerrados bajo `crates/magatzem-ui/src/components/` (`button`, `badge`, `kpi`, `input`, `filter_bar`, `panel`) cumpliendo escala 4-en-4, radios industriales y targets >= 36 px.
**Acceptance criteria:**
- [x] Existen y compilan `button.rs`, `badge.rs`, `kpi.rs`, `input.rs`, `filter_bar.rs`, `panel.rs` y `mod.rs`.
- [x] Los componentes aceptan `WarehousePalette` y usan `FONT_DISPLAY`/`FONT_UI` y `IconName`.
**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui --lib`
**Dependencies:** T03
**Files likely touched:** `crates/magatzem-ui/src/components/*.rs`
**Estimated scope:** M

## T05: Implementar sidebar colapsable y conectar bootstrap desktop
**Status:** Done
**Description:** Reemplazar la barra superior de navegación por un sidebar lateral agrupado y colapsable con conmutador de tema Claro/Oscuro, registrando fuentes y `AppTheme` en `main.rs` y `shell.rs`.
**Acceptance criteria:**
- [x] `navigation.rs` agrupa en Operación, Logística y Sistema, ocultando `Por revisar` cuando `pending_review_total == 0`.
- [x] `main.rs` registra las fuentes embebidas y `AppTheme::default()`, y `shell.rs` renderiza sidebar + cuerpo en fila.
**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui --test catalog_tests`
**Dependencies:** T04
**Files likely touched:** `crates/magatzem-ui/src/navigation.rs`, `crates/magatzem-desktop/src/main.rs`, `crates/magatzem-desktop/src/shell.rs`, `crates/magatzem-ui/src/lib.rs`
**Estimated scope:** M

## T06: Refactorizar Tablero Diario, review_panel.rs y lib.rs (Bloque A)
**Status:** Done
**Description:** Rediseñar el Tablero Diario con `PageHeader`, `KpiTile`, barra de búsqueda HID/filtros y tabla hairline de filas con `-1` / `+1` (alto contraste neutro) + `Ficha`, junto a `review_panel.rs` y `MagatzemShell`.
**Acceptance criteria:**
- [x] `dashboard.rs` y `review_panel.rs` leen `active_palette(cx)` y usan componentes compartidos e iconos Phosphor.
- [x] Todos los `debug_selector` e invariantes de teclado/HID/auth de `dashboard_tests` pasan.
**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui --test dashboard_tests`
**Dependencies:** T05
**Files likely touched:** `crates/magatzem-ui/src/dashboard.rs`, `crates/magatzem-ui/src/review_panel.rs`, `crates/magatzem-ui/src/lib.rs`
**Estimated scope:** M

## T07: Refactorizar Catálogo y Ficha de Artículo (Bloque B)
**Status:** Done
**Description:** Migrar `catalog_view.rs` y `item_detail.rs` a los nuevos componentes, pestañas segmentadas, formulario adaptativo por `item_kind` y tablas hairline de lotes FEFO y Kardex.
**Acceptance criteria:**
- [x] Ambos módulos leen `active_palette(cx)`, usan escala 4-en-4 e iconos Phosphor.
- [x] Se conservan `fefo-expiry-hint`, `reusable-asset-fields`, `fefo-batches-section` y botones `btn-*`.
**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui --test catalog_tests`
**Dependencies:** T06
**Files likely touched:** `crates/magatzem-ui/src/catalog_view.rs`, `crates/magatzem-ui/src/item_detail.rs`
**Estimated scope:** M

## T08: Refactorizar Conteo Rápido, Reposición y Recepción (Bloque C)
**Status:** Done
**Description:** Migrar los 3 flujos operativos diarios (`cycle_count_view.rs`, `restock_view.rs`, `receiving_view.rs`) a tablas hairline con `tabular_nums()`, banners de bloqueo y botones reutilizables.
**Acceptance criteria:**
- [x] Los 3 módulos usan `active_palette(cx)`, componentes industriales e iconos Phosphor.
- [x] Se conservan todos los selectores `cc-open-batch-*`, `recv-*` y `restock-printable-preview`.
**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui --test cycle_count_tests --test restock_tests`
**Dependencies:** T07
**Files likely touched:** `crates/magatzem-ui/src/cycle_count_view.rs`, `crates/magatzem-ui/src/restock_view.rs`, `crates/magatzem-ui/src/receiving_view.rs`
**Estimated scope:** M

## T09: Refactorizar Incidencias, Analítica y Administración (Bloque D)
**Status:** Done
**Description:** Migrar `incidents_view.rs`, `analytics_view.rs` y `workspace_admin_view.rs` al sistema industrial, usando `KpiTile`, `SegmentedTabs`, `Banner` y tablas limpias.
**Acceptance criteria:**
- [x] Los 3 módulos leen `active_palette(cx)`, usan escala 4-en-4 e iconos Phosphor.
- [x] Se conservan todos los selectores `analytics-*` y `admin-*` y guardias RBAC/offline.
**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui --test analytics_admin_tests`
**Dependencies:** T08
**Files likely touched:** `crates/magatzem-ui/src/incidents_view.rs`, `crates/magatzem-ui/src/analytics_view.rs`, `crates/magatzem-ui/src/workspace_admin_view.rs`
**Estimated scope:** M

## T10: Añadir tests de UI/tema/sidebar y verificar workspace completo
**Status:** Done
**Description:** Añadir tests para fuentes embebidas, iconos Phosphor, toggle de tema Claro/Oscuro, colapso del sidebar y visibilidad condicional de «Por revisar», y ejecutar la suite completa + Clippy.
**Acceptance criteria:**
- [x] Tests nuevos en `magatzem-ui` y `magatzem-desktop` validan tema, fuentes, iconos y sidebar.
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan con código 0.
**Verification:**
- [x] Full suite: `cmd /c 'call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked'`
- [x] Lints: `cmd /c 'call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo clippy --workspace --all-targets -- -D warnings'`
**Dependencies:** T09
**Files likely touched:** `crates/magatzem-ui/tests/*.rs`, `crates/magatzem-desktop/tests/*.rs`
**Estimated scope:** M

## T11: Auditoría post-rediseño (Bloques 1–3 y pruebas iniciales)
**Status:** Done
**Description:** Corregir contraste WCAG AA `#D43D0A`, estados hover/disabled, `flex_shrink_0` en paneles/tablas, toggle-trap y resaltado de «Por revisar», banners semánticos (`infer_feedback_tone`), limpieza de doble borde y revisión inicial de las 10 vistas.
**Acceptance criteria:**
- [x] Contraste AA `>= 4.5:1` verificado en ambos temas (`design_system_tests.rs`).
- [x] Navegación a `AppSection::Review` sin toggle-trap y limpieza de `AlertFilter::PendingReview` al volver al Tablero (`desktop_flow_tests.rs`).
**Verification:**
- [x] Focused & full tests: `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace --locked` (148 passed, 0 failed).
**Dependencies:** T10
**Files likely touched:** `DESIGN.md`, `crates/magatzem-ui/src/**`, `crates/magatzem-desktop/src/shell.rs`, `crates/magatzem-ui/tests/design_system_tests.rs`, `crates/magatzem-desktop/tests/desktop_flow_tests.rs`
**Estimated scope:** L

## T12: Correcciones de segunda pasada (bugs, layout, componentes y copy)
**Status:** Done
**Description:** Corregir falsos positivos de `infer_feedback_tone` (`Solo se pueden recibir...`, `Sin conexión: se requiere...`, `Lote puesto en cuarentena`, validaciones), completar `.flex_shrink_0()` en scroll containers y filas, aplicar Von Restorff en `RestockView`, agregar `cx.stop_propagation()` en primitivos, guardias `Ctrl/Alt` en `WorkspaceAdminView` y `RestockView`, `.min_w_0()`/`.truncate()` anti-desborde, `tabular_nums()`, `line_height(20 px)`, copy sin jerga de sync, limpieza de `banner_bg`/`banner_border`, botones cancelar edición y `disabled` por permisos.
**Acceptance criteria:**
- [x] Todos los hallazgos P0, P1 y P2 de la segunda auditoría corregidos.
- [x] Pruebas unitarias ampliadas para todos los casos límite de `infer_feedback_tone`.
**Verification:**
- [x] `cargo clippy --workspace --all-targets -- -D warnings`
- [x] `cargo test --workspace --locked`
**Dependencies:** T11
**Files likely touched:** `DESIGN.md`, `crates/magatzem-ui/src/**`, `crates/magatzem-desktop/src/shell.rs`, `crates/magatzem-ui/tests/design_system_tests.rs`
**Estimated scope:** L

## T13: Re-revisión final y cierre de cabos sueltos
**Status:** Done
**Description:** Repetir auditoría de lectura completa sobre los archivos modificados tras T12, confirmar 0 regresiones visuales/UX o tokens muertos y cerrar `plan.md` y `todo.md`.
**Acceptance criteria:**
- [x] Re-auditoría limpia sin hallazgos abiertos en UI/UX ni `DESIGN-RULES.md`.
- [x] `cargo clippy --workspace --all-targets -- -D warnings` y `cargo test --workspace --locked` en 0 tras la edición final.
**Verification:**
- [x] Static audit + `cargo clippy --workspace --all-targets -- -D warnings` + `cargo test --workspace --locked` (148 passed, 0 failed)
**Dependencies:** T12
**Files likely touched:** `tasks/P-20261218-04-industrial-ui-overhaul/{plan.md,todo.md}`
**Estimated scope:** S
