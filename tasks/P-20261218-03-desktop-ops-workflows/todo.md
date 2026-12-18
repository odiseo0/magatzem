# Task List: P-20261218-03-desktop-ops-workflows

**Plan:** [plan.md](plan.md)
**Updated:** 2026-12-18

> Comando base de verificación en Windows PowerShell 5.1 (`CARGO_HOME=D:\.cargo`):
> `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

---

## T01: Añadir migración SQLite `0004_movements_view_op_index.sql` (`uq_mov_ws_op_sub` con `batch_id` y `rfid_tag_id`)

**Status:** Done

**Description:** Crear la migración idempotente `crates/magatzem-storage/src/migrations/0004_movements_view_op_index.sql` ejecutada dentro de `BEGIN IMMEDIATE` sobre esquema v3 (tras `0003_workspace_role_integration.sql`) para recrear el índice único `uq_mov_ws_op_sub` en `movements_view` incluyendo `COALESCE(batch_id, '')` y `COALESCE(rfid_tag_id, '')`. Actualizar `MIGRATIONS` y `assert_eq!(version_count, 4)` en `migrations.rs`. Evita colisiones `UNIQUE constraint failed` en splits FEFO multi-lote y ráfagas RFID multi-tag. Habilita `T02`.

**Acceptance criteria:**
- [x] `0004_movements_view_op_index.sql` se aplica idempotente sobre v3 en `BEGIN IMMEDIATE` y `migrations.rs` verifica `version_count == 4`.
- [x] SQLite proyecta sin error múltiples filas en `movements_view` con igual `(workspace_id, operation_id, item_id, location_id, movement_kind)` cuando difieren en `batch_id` o `rfid_tag_id`.
- [x] Pruebas en `persistence_tests.rs` validan splits FEFO multi-lote y múltiples `rfid_tag_id` tras cierre y reapertura en disco.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: inspeccionar `sqlite_master` confirmando la definición de `uq_mov_ws_op_sub` con `batch_id` y `rfid_tag_id`.

**Dependencies:** None

**Files likely touched:**
- `crates/magatzem-storage/src/migrations/0004_movements_view_op_index.sql`
- `crates/magatzem-storage/src/migrations.rs`
- `crates/magatzem-storage/tests/persistence_tests.rs`

**Estimated scope:** S

---

## T02: Ampliar `magatzem-storage` (`outbox.rs`, `queries.rs`, `error.rs`) para traslados `transfer_out`, lotes, entidades offline encadenadas, `role`/`permissions`, catálogo, plantillas y RFID

**Status:** Done

**Description:** Extender `magatzem-storage` en `BEGIN IMMEDIATE`: (1) ampliar `RecordMovementPayload` con `target_location_id`, `batch_code`, `expires_at`, `unit_cost`, `unit_sale_price`, `currency` y `new_asset_status` usando **`movementKind = "transfer_out"` + `targetLocationId`** en traslados (jamás `"transfer"`) y `purchase_in` + `batchCode`/`expiresAt` en ingresos con lote; (2) ampliar `StockDeltaIntent` con `target_location_id: Option<Uuid>` para que `read_folded_balance_parts` y `load_active_stock_deltas` plieguen `-qty` en origen y `+qty` en destino bajo una sola fila `local_intents`; (3) encolar + plegar (`entity_upsert`, `batch_status_change`) `CreateLocation`/`UpdateLocation`, `CreateSupplier`/`UpdateSupplier`, `CreateItem`/`UpdateItem`/`UpsertItemUom` (UUIDv7 cliente + `depends_on_json` hacia `media_cache_queue`), `ApplyStarterTemplate`, `RegisterRfidTag`/`UpdateRfidTag` y `QuarantineBatch`/`ReleaseBatch` (consultando en solo lectura los DTOs Fase 2 en `D:\Github\magatzem-api` para exactitud de campos); (4) extender `ensure_active_item`/`ensure_active_entity` para reconocer entidades recién creadas en `local_intents` y encadenar `depends_on`; (5) exponer `role` + `permissions` en `DashboardBundle`, añadir consultas plegadas de Ficha (Kardex, lotes FEFO, UOMs, RFID) y `StorageError::BatchRequiredForPositiveAdjustment` en `error.rs`. Habilita `T03`, `T04` y `T11`/`T12`.

**Acceptance criteria:**
- [x] Traslados usan `"transfer_out"` + `targetLocationId` en `payload_json`, pliegan `-qty` en origen y `+qty` en destino en `queries.rs`/`outbox.rs`, y las altas offline encadenan `depends_on` con movimientos o fotos sin mutar `*_view`.
- [x] `DashboardBundle` incluye `role: WorkspaceRole` y `permissions: WorkspacePermissions`; `StorageError::BatchRequiredForPositiveAdjustment` queda tipado en `error.rs` y cubierto en reintentos/descartes sin romper `sync_outbox`.
- [x] Pruebas en `persistence_tests.rs` verifican traslados, alta de ítem offline con foto + movimiento dependiente, cuarentenas y tags RFID tras reapertura en disco.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: verificar que `payload_json` de `RecordMovement` (`transfer_out`) y catálogo coincide exactamente con `contracts/api-v1/schemas.json`.

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-storage/src/error.rs`
- `crates/magatzem-storage/src/outbox.rs`
- `crates/magatzem-storage/src/queries.rs`
- `crates/magatzem-storage/src/lib.rs`
- `crates/magatzem-storage/tests/persistence_tests.rs`

**Estimated scope:** M

---

## T03: Implementar navegación (`navigation.rs`), `role`/`permissions` en `DashboardData` y vistas adaptativas Catálogo/Ubicaciones/Proveedores (`catalog_view.rs`) en `magatzem-ui`

**Status:** Done

**Description:** Exponer `role: WorkspaceRole` y `permissions: WorkspacePermissions` en `DashboardData` (`dashboard.rs`, jamás tratando `WorkspaceRole::Integration` como `Owner`), crear `crates/magatzem-ui/src/navigation.rs` (pestañas adaptadas a permisos entre *Tablero*, *Catálogo*, *Conteo Rápido*, *Reposición y Recepción*, *Incidencias*, *Analítica* y *Administración*), y crear `crates/magatzem-ui/src/catalog_view.rs` con formularios adaptativos por `item_kind` (`consumable` / `expirable_consumable` / `reusable_asset`), tabla Multi-UOM, botón adjuntar foto desacoplado de OS (`on_pick_photo`), y CRUD de ubicaciones + proveedores aplicando `laws-of-ux` (`tabular-nums`, texto + ícono, `>= 36px` y `FocusTarget` aislado de HID). Habilita `T05`.

**Acceptance criteria:**
- [x] El formulario de catálogo muestra `asset_status`/mantenimiento solo con `item_kind = reusable_asset` y habilita reglas de caducidad solo con `expirable_consumable`.
- [x] `NavigationBar` oculta/bloquea secciones sin permiso y `FocusTarget` impide que escribir en formularios dispare filtros o decodificación HID.
- [x] Pruebas *headless* `#[gpui::test]` validan navegación por rol/permisos (incluyendo `Integration != Owner`), formularios adaptativos por `item_kind` y callbacks.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar en `crates/magatzem-ui/Cargo.toml` ausencia de `rusqlite`, `ureq`, `gpui_platform`, `magatzem-sync` o `smol`.

**Dependencies:** T02

**Files likely touched:**
- `crates/magatzem-ui/src/navigation.rs`
- `crates/magatzem-ui/src/catalog_view.rs`
- `crates/magatzem-ui/src/dashboard.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-ui/tests/catalog_tests.rs`

**Estimated scope:** M

---

## T04: Implementar ingesta segura de fotos locales (`hardware.rs`, `sha2`/`hex`) y descarga bajo demanda en `sync_worker.rs`

**Status:** Done

**Description:** Añadir `sha2 = { workspace = true }` y `hex = { workspace = true }` en `crates/magatzem-desktop/Cargo.toml`; implementar en `crates/magatzem-desktop/src/hardware.rs` una función/servicio de ingesta segura de fotos locales en `media_cache/` (validando extensión/MIME `image/jpeg`, `image/png`, `image/webp` por firma/encabezado, límite de tamaño, cálculo de SHA-256 y copia atómica, separado del diálogo asíncrono `cx.prompt_for_paths` en UI) habilitando `photo_capture = true` en `DesktopHardwareBridge`; y añadir en `sync_worker.rs` (`SyncWorkerCommand::EnsureCachedMedia { media_id, purpose, mime_type_hint }` -> `MediaQueueWorker::ensure_cached_download` -> `SyncUiEvent::MediaCached`) la descarga bajo demanda desde Garage S3 para Ficha e Incidencias. Habilita `T05`, `T08` y `T12`.

**Acceptance criteria:**
- [x] Ingesta local valida MIME permitido (`JPEG`/`PNG`/`WebP`), tamaño > 0 y <= límite, calcula SHA-256 real y copia a `media_cache/` sin introducir `aws-lc-rs` ni crates de red nuevos.
- [x] `SyncWorkerHandle` procesa `EnsureCachedMedia` usando `MediaQueueWorker::ensure_cached_download` fuera del hilo UI y emite `MediaCached` o error accionable sin bloquear GPUI.
- [x] Pruebas unitarias en `hardware.rs` y mock en `desktop_sync_tests.rs` cubren MIME inválido, cálculo SHA-256 + copia y descarga bajo demanda.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-desktop hardware desktop_sync_tests --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo tree -d && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar en `cargo tree -d` cero dependencias duplicadas ni `aws-lc-rs`.

**Dependencies:** T02

**Files likely touched:**
- `crates/magatzem-desktop/Cargo.toml`
- `crates/magatzem-desktop/src/hardware.rs`
- `crates/magatzem-desktop/src/sync_worker.rs`
- `crates/magatzem-desktop/tests/desktop_sync_tests.rs`

**Estimated scope:** S

---

## T05: Implementar Ficha de Detalle (`item_detail.rs` con Kardex, FEFO, cuarentena e ingreso con lote) y composición multi-sección en `magatzem-desktop`

**Status:** Done

**Description:** Crear `crates/magatzem-ui/src/item_detail.rs` con foto (caché o descarga vía `SyncWorkerHandle`), saldos por ubicación, acción de traslado (`transfer_out`), formulario compacto **«Ingresar lote con vencimiento»** (`purchase_in` + `batchCode` + `expiresAt`), historial cronológico del Kardex (`tabular-nums`, método de captura), tabla de lotes FEFO con bandas (`expired`, `expiring_30d`, `expiring_60d`, `expiring_90d`, `valid`), acciones de cuarentena (motivo obligatorio)/liberación y etiquetas RFID vinculadas; cablear `NavigationBar`, `CatalogView`, `ItemDetailView`, `cx.prompt_for_paths` -> `hardware.rs` en `cx.background_spawn` y rutas `FocusTarget`/HID en `DesktopAppService` y `DesktopRootView`. Completa `Phase 3A` y habilita `T06`, `T09` y `T13`.

**Acceptance criteria:**
- [x] La Ficha de un `expirable_consumable` muestra lotes FEFO con banda ícono + texto + `tabular-nums`, permite ingresar nuevo lote con `batchCode`/`expiresAt`, traslados `transfer_out` y exige motivo en cuarentena.
- [x] Toda selección de foto usa `cx.prompt_for_paths` en UI y copia/hashing + escritura SQLite en `cx.background_spawn`, manteniendo `media_cache_queue` + `depends_on_json` sin congelar GPUI.
- [x] Pruebas *headless* `#[gpui::test]` en `magatzem-desktop` verifican navegación Tablero ↔ Catálogo ↔ Ficha, foto offline + movimiento dependiente y persistencia tras reinicio.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui -p magatzem-desktop --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar que ninguna lectura SQLite o de archivos corre síncronamente en `Render::render`.

**Dependencies:** T03, T04

**Files likely touched:**
- `crates/magatzem-ui/src/item_detail.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-desktop/src/app_service.rs`
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-desktop/tests/desktop_flow_tests.rs`

**Estimated scope:** M

---

## C01: Después de T01–T05 (Esquema v4, Fotos, Catálogo adaptativo y Ficha Kardex/FEFO verificados)
- [x] `0004_movements_view_op_index.sql` proyecta splits FEFO multi-lote y ráfagas RFID multi-tag sin colisiones `UNIQUE`
- [x] Traslados (`transfer_out`), altas offline encadenadas, fotos en `media_cache_queue` (`depends_on_json`) y Ficha FEFO/Kardex funcionan sin mutar `*_view`
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Revisión y aprobación del usuario

---

## T06: Implementar persistencia, plegado optimista multi-ítem y encolado offline de `SubmitCycleCount` y `CreateIncident`/`ResolveIncident` en `magatzem-storage`

**Status:** Done

**Description:** Extender `crates/magatzem-storage` (`outbox.rs`, `queries.rs`, `lib.rs`) leyendo en modo solo lectura los payloads Fase 2 de `D:\Github\magatzem-api` para exactitud 1:1: (1) preparar sesiones de conteo cíclico por `location_id`/`abc_scope`, evaluar líneas con `magatzem_core::cycle_count`, rechazar cualquier línea `expirable_consumable` con `delta > 0` mediante `StorageError::BatchRequiredForPositiveAdjustment` sin escrituras parciales, e integrar las líneas de `cycle_count_submit` dentro de `read_folded_balance_parts` y `load_active_stock_deltas` para plegado optimista multi-ítem; (2) encolar `CreateIncident` (UUIDv7 cliente + `depends_on_json` hacia `media_cache_queue`) y `ResolveIncident` con `incident_upsert`. Habilita `T07` y `T08`.

**Acceptance criteria:**
- [x] `SubmitCycleCount` bloquea `delta > 0` en `expirable_consumable` con `StorageError::BatchRequiredForPositiveAdjustment` antes de abrir/confirmar mutación, y los deltas válidos (`delta < 0` o `consumable`) se pliegan en saldo local.
- [x] `CreateIncident` con foto local guarda `media_cache_queue` (`local_pending`) y `sync_outbox.depends_on_json` en una transacción `BEGIN IMMEDIATE`.
- [x] Pruebas en `persistence_tests.rs` verifican plegado de conteos multi-ítem, incidencia con foto encadenada y persistencia tras reinicio.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar en `persistence_tests.rs` que `-1/+1` en el tablero respeta el nuevo saldo plegado tras un conteo cíclico negativo offline.

**Dependencies:** T05

**Files likely touched:**
- `crates/magatzem-storage/src/outbox.rs`
- `crates/magatzem-storage/src/queries.rs`
- `crates/magatzem-storage/src/lib.rs`
- `crates/magatzem-storage/tests/persistence_tests.rs`

**Estimated scope:** M

---

## T07: Construir vista GPUI de Conteo Rápido por ubicación (100% teclado `Tab`/`Enter` + HID + bloqueo sobrante `expirable_consumable`)

**Status:** Done

**Description:** Crear `crates/magatzem-ui/src/cycle_count_view.rs` implementando el **Momento 2** (`docs/investigacion-inicial.md` §6.1): selector de ubicación, lista operable 100% por teclado (`Tab` siguiente fila, `Enter` confirma fila y avanza, soporte HID aislado mediante `FocusTarget` explícito para saltar al SKU escaneado), visualización agrupada de stock sistema, cantidad contada y delta en vivo (`tabular-nums`, ícono + texto), y bloqueo explícito de `delta > 0` en `expirable_consumable` con botón directo (`>= 36px`) para abrir el flujo **«Ingresar lote con vencimiento»** de `T05`. Habilita `T08`.

**Acceptance criteria:**
- [x] `Tab` / `Enter` recorre filas secuencialmente sin ratón y actualiza deltas (`+2`, `-1`, `0`) en vivo con `tabular-nums`.
- [x] En `expirable_consumable` con `counted_qty > system_qty`, la fila muestra aviso texto + ícono y botón para abrir ingreso con lote/vencimiento en lugar de confirmar ajuste ciego.
- [x] Pruebas *headless* `#[gpui::test]` validan navegación por teclado, aislamiento de `FocusTarget` frente a HID y bloqueo de sobrante caducable.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar en `cycle_count_view.rs` que los inputs numéricos no disparan búsquedas globales del tablero.

**Dependencies:** T06

**Files likely touched:**
- `crates/magatzem-ui/src/cycle_count_view.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-ui/tests/cycle_count_tests.rs`

**Estimated scope:** M

---

## T08: Construir flujo de Incidencia Rápida (<10 s con foto vía `cx.prompt_for_paths` + `hardware.rs`), error tipado y cableado en `magatzem-desktop`

**Status:** Done

**Description:** Crear `crates/magatzem-ui/src/incidents_view.rs` (disparador rápido <10 s desde tablero/recepción con tipo de incidencia, nota corta, botón adjuntar foto y listado/cierre de incidencias), añadir manejo claro en español para `StorageError::BatchRequiredForPositiveAdjustment` en `format_storage_error` (`app_service.rs`), y cablear `T06`–`T08` en `DesktopAppService` y `DesktopRootView` (`shell.rs`, `desktop_flow_tests.rs`) usando `cx.prompt_for_paths` + ingesta de foto de `T04` en `cx.background_spawn`. Completa `Phase 3B` y habilita `T14`.

**Acceptance criteria:**
- [x] Capturar una incidencia con foto local en un solo flujo valida archivo vía `hardware.rs`, escribe `media_cache_queue` + `sync_outbox` en `cx.background_spawn` y actualiza UI con `cx.notify()`.
- [x] El bloqueo de sobrante caducable desde Conteo Rápido abre limpiamente el formulario de ingreso con lote/vencimiento o muestra mensaje español accionable sin panics.
- [x] Pruebas *headless* `#[gpui::test]` en `magatzem-desktop` verifican conteo rápido completo e incidencia rápida con foto persistida offline.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui -p magatzem-desktop --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar en SQLite que `CreateIncident` offline queda enlazado vía `depends_on_json` hacia `media_cache_queue`.

**Dependencies:** T07

**Files likely touched:**
- `crates/magatzem-ui/src/incidents_view.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-desktop/src/app_service.rs`
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-desktop/tests/desktop_flow_tests.rs`

**Estimated scope:** M

---

## C02: Después de T05–T08 (Conteo Rápido e Incidencias con foto verificados)
- [x] Conteo Rápido navega por teclado (`Tab`/`Enter`), pliega deltas offline y bloquea `delta > 0` en `expirable_consumable` hacia ingreso con lote/vencimiento
- [x] Incidencia rápida con foto local valida MIME/tamaño/SHA-256 en background y escribe `media_cache_queue` + `sync_outbox` sin requerir red
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Revisión y aprobación del usuario

---

## T09: Implementar persistencia, plegado multi-ítem y encolado offline de reposición (`UpsertRestockOrder`/`SendRestockOrder`) y recepción a ciegas (`ReceiveRestockOrder`) en `magatzem-storage`

**Status:** Done

**Description:** Extender `crates/magatzem-storage` (`queries.rs`, `outbox.rs`, `lib.rs`) leyendo en modo solo lectura los contratos Fase 2 en `D:\Github\magatzem-api` para exactitud 1:1: consultar sugerencias agrupadas por proveedor reutilizando `magatzem_core::whatsapp::{group_restock_by_supplier, UomPackDisplay}` sobre saldos bajo `min_stock` plegados (`suggested_qty = max(par_level - current_qty, 0)`), leer `restock_orders_view` + `restock_order_items_view` plegadas con `local_intents` (`restock_order_upsert`, `restock_receive`), y encolar `BEGIN IMMEDIATE` para `UpsertRestockOrder` (UUIDv7 cliente), `SendRestockOrder` y `ReceiveRestockOrder` (integrando aumentos multi-ítem y lotes de `restock_receive` dentro de `read_folded_balance_parts` y `load_active_stock_deltas`, validando lote/caducidad en `expirable_consumable` y abriendo incidencia `quantity_mismatch` ante diferencias). Habilita `T10` y `T11`.

**Acceptance criteria:**
- [x] La consulta de sugerencias reutiliza `magatzem_core::whatsapp::group_restock_by_supplier` y refleja órdenes e intenciones activas sin mutar `*_view`.
- [x] `ReceiveRestockOrder` exige `batch_code` y `expires_at` en `expirable_consumable` y pliega inmediatamente en `queries.rs`/`outbox.rs` el stock recibido en cada línea.
- [x] Pruebas en `persistence_tests.rs` validan `draft -> sent -> received` offline y aumento inmediato del saldo plegado tras cierre/reapertura.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar en `persistence_tests.rs` que recibir a ciegas suma stock plegado sin mutar `restock_orders_view` ni `stock_balances_view`.

**Dependencies:** T05

**Files likely touched:**
- `crates/magatzem-storage/src/queries.rs`
- `crates/magatzem-storage/src/outbox.rs`
- `crates/magatzem-storage/src/lib.rs`
- `crates/magatzem-storage/tests/persistence_tests.rs`

**Estimated scope:** M

---

## T10: Construir vista GPUI de Reposición por Proveedor con copia para WhatsApp (`magatzem-core::whatsapp`) e impresión

**Status:** Done

**Description:** Crear `crates/magatzem-ui/src/restock_view.rs` implementando el **Momento 3** («¿Qué toca pedir hoy?»): tarjetas por proveedor habitual (`tabular-nums` en saldo actual, mínimo, objetivo y sugerido), creación/edición de borrador (`UpsertRestockOrder`), botón primario **«Copiar para WhatsApp»** usando directamente `magatzem_core::whatsapp::format_whatsapp_order` + `cx.write_to_clipboard` (sin duplicar formateo), exportación/vista imprimible texto y botón «Marcar como enviada» (`SendRestockOrder`). Habilita `T11`.

**Acceptance criteria:**
- [x] Cada tarjeta de proveedor agrupa ítems con `suggested_qty > 0`, permite ajustar cantidades y copia al portapapeles texto limpio generado por `format_whatsapp_order`.
- [x] Todos los estados de orden (`Borrador`, `Enviada`, `Recibida`, `Cancelada`) usan ícono + texto y `tabular-nums`.
- [x] Pruebas *headless* `#[gpui::test]` validan creación de borrador, contenido en portapapeles vía `cx.read_from_clipboard()` y transición `Borrador -> Enviada`.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: inspeccionar la salida copiada desde `restock_view.rs` verificando formato legible en WhatsApp sin HTML.

**Dependencies:** T09

**Files likely touched:**
- `crates/magatzem-ui/src/restock_view.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-ui/tests/restock_tests.rs`

**Estimated scope:** M

---

## T11: Construir vista GPUI de Recepción a Ciegas (`blind_receiving`) y cablear en `magatzem-desktop`

**Status:** Done

**Description:** Crear `crates/magatzem-ui/src/receiving_view.rs` implementando el **Momento 4** (~2 minutos): cuando `blind_receiving = true`, oculta `requested_qty` durante la captura física, soporta escaneo continuo HID / entrada rápida de `counted_qty` (con `FocusTarget` explícito), muestra `batch_code` + `expires_at` solo en líneas `expirable_consumable` más coste unitario opcional, y revela el resumen de discrepancias (`counted - requested`) al confirmar; cablear `T09`–`T11` en `DesktopAppService` y `DesktopRootView`. Completa `Phase 3C` y habilita `T14`.

**Acceptance criteria:**
- [x] Con `blind_receiving = true`, `requested_qty` jamás se renderiza antes de confirmar la recepción; al confirmar muestra discrepancias con ícono + texto + `tabular-nums`.
- [x] Los campos `batch_code` y `expires_at` aparecen únicamente en líneas `expirable_consumable` (Progressive Disclosure).
- [x] Pruebas *headless* `#[gpui::test]` en `magatzem-desktop` verifican recepción a ciegas offline completa y aumento de saldo persistido tras reinicio.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui -p magatzem-desktop --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar que líneas `consumable` omiten lote/caducidad y `ReceiveRestockOrder` corre en `cx.background_spawn`.

**Dependencies:** T10

**Files likely touched:**
- `crates/magatzem-ui/src/receiving_view.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-desktop/src/app_service.rs`
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-desktop/tests/desktop_flow_tests.rs`

**Estimated scope:** M

---

## C03: Después de T08–T11 (Reposición WhatsApp y Recepción a Ciegas verificados)
- [x] Sugerencias agrupadas por proveedor generan texto limpio de WhatsApp al portapapeles (`cx.write_to_clipboard`)
- [x] Recepción a ciegas oculta `requested_qty` en captura, exige lote/caducidad solo en `expirable_consumable`, pliega entradas optimistas y calcula discrepancias al confirmar
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Revisión y aprobación del usuario

---

## T12: Implementar clientes HTTP *online-only* en `magatzem-sync` y comandos/eventos en `sync_worker.rs` (Analítica, RBAC, tokens y lookup EPC RFID)

**Status:** Done

**Description:** Añadir en `crates/magatzem-sync` (`contracts.rs`, `http_client.rs`, `http_sse_integration.rs`) los DTOs y clientes *online-only* leyendo en solo lectura `D:\Github\magatzem-api` para alinear contratos Fase 2: analítica (`GET /v1/analytics/weekly-kpis`, `GET /v1/analytics/abc`, `GET /v1/analytics/replenishment-recommendations`), miembros RBAC (`GET /v1/workspace/members`, `PUT /v1/workspace/members/{userId}/permissions`), tokens (`GET/POST/DELETE /v1/integration-tokens`), y lookup RFID (`GET /v1/rfid/tags/{epc}`, sin `GET /v1/rfid/tags` inexistente). Exponer comandos/eventos *online-only* correspondientes en `crates/magatzem-desktop/src/sync_worker.rs` para que la UI los invoque sin poseer `ApiHttpClient`. Habilita `T13`.

**Acceptance criteria:**
- [x] `ApiHttpClient` implementa exactamente las rutas autoritativas (`analytics/*`, `workspace/members*`, `integration-tokens*`, `rfid/tags/{epc}`) redactando secretos de tokens en `Debug`.
- [x] `SyncWorkerHandle` ejecuta esas consultas/mutaciones *online-only* fuera del hilo UI y devuelve errores claros sin conexión sin tocar `sync_outbox`.
- [x] Pruebas de integración mock en `http_sse_integration.rs` y `sync_worker.rs` verifican serialización, cabeceras `X-Workspace-Id` y manejo de `403`/`503`.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync -p magatzem-desktop sync_worker --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: confirmar que `CreateIntegrationToken` devuelve el token plano en memoria únicamente al evento UI sin escribir en SQLite ni logs `Debug`.

**Dependencies:** T04

**Files likely touched:**
- `crates/magatzem-sync/src/contracts.rs`
- `crates/magatzem-sync/src/http_client.rs`
- `crates/magatzem-sync/tests/http_sse_integration.rs`
- `crates/magatzem-desktop/src/sync_worker.rs`

**Estimated scope:** M

---

## T13: Construir vistas GPUI de Analítica (4 KPIs/ABC/ROP-EOQ + Plantillas Iniciales) y Administración *online-only* (RBAC `Owner`, tokens, RFID) y cablear en `magatzem-desktop`

**Status:** Done

**Description:** Crear `crates/magatzem-ui/src/analytics_view.rs` (4 KPIs semanales del lunes, `costCoveragePct`, tabla ABC 80/15/5 y ROP/EOQ accesibles solo con `analytics_read`, aviso claro offline, más selector de Plantillas Iniciales `ApplyStarterTemplate` de `T02`) y `crates/magatzem-ui/src/workspace_admin_view.rs` (gestión RBAC e `integration_tokens` restringida estrictamente a `role == WorkspaceRole::Owner` y deshabilitada offline mostrando secreto una sola vez, además de alta/edición local de etiquetas RFID vía `RegisterRfidTag`/`UpdateRfidTag` de `T02` + lookup por EPC); cablear ambas vistas a través de `SyncWorkerHandle` y `DesktopAppService` en `magatzem-desktop/src/shell.rs`. Habilita `T14`.

**Acceptance criteria:**
- [x] `analytics_view.rs` exige `analytics_read == true`, muestra advertencia clara cuando `costCoveragePct < 100%` o falta red, y `ApplyStarterTemplate` se encola offline con `inventory_manage`.
- [x] `workspace_admin_view.rs` restringe miembros/tokens a `role == Owner` (jamás `WorkspaceRole::Integration`), muestra el secreto de token una sola vez y permite registrar/editar `rfid_tags` offline + buscar por EPC online.
- [x] Pruebas *headless* `#[gpui::test]` en `magatzem-ui` y `desktop_flow_tests.rs` validan guardas por rol/permiso, copia única de secreto y aplicación de plantillas.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui -p magatzem-desktop --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: verificar con roles `Member` e `Integration` que las acciones `Owner`-only quedan bloqueadas con mensaje claro.

**Dependencies:** T05, T12

**Files likely touched:**
- `crates/magatzem-ui/src/analytics_view.rs`
- `crates/magatzem-ui/src/workspace_admin_view.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-desktop/tests/desktop_flow_tests.rs`

**Estimated scope:** M

---

## T14: Re-vendorear `contracts/api-v1/` (Fase 2), soportar `clientId` opcional, validar contrato completo, probar E2E integral y auditar `code-review` + `laws-of-ux`

**Status:** Done

**Description:** Copiar la exportación final Fase 2 de `D:\Github\magatzem-api\contracts\api-v1/` tras el cierre de `P-20261218-01-api-phase2-operations` (sin editar `magatzem-api`), soportar `clientId` opcional automático en `AuthPublicConfigDto` (`GET /v1/auth/config` con fallback a `MAGATZEM_OIDC_CLIENT_ID`), ampliar `contract_check.rs` validando el 100% de rutas y acciones Fase 1 + Fase 2 (incluyendo `/v1/sync/conflicts/{id}/resolve`, analítica, RBAC, tokens, RFID y media), crear la suite E2E integral (`crates/magatzem-desktop/tests/desktop_e2e_v1_tests.rs`) cubriendo Authentik PKCE + los 4 momentos + media presigned + conflictos «Por revisar» + analítica, y ejecutar auditoría final `code-review` + `laws-of-ux`. Completa `Phase 3D`.

**Acceptance criteria:**
- [x] `contracts/api-v1/` coincide byte a byte con la exportación final Fase 2 de `magatzem-api` y `contract_check.rs` pasa al 100% en todas las rutas/acciones v1.
- [x] `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo tree -d` (sin `aws-lc-rs`) y `cargo tree -p magatzem-core` pasan con 0 errores y 0 advertencias.
- [x] La suite `desktop_e2e_v1_tests.rs` cubre los 4 momentos + media + analítica + «Por revisar» y la auditoría `code-review` + `laws-of-ux` queda sin hallazgos pendientes.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync contract_check --locked && cargo test -p magatzem-desktop desktop_e2e_v1_tests --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo tree -d && cargo tree -p magatzem-core && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: comparar hashes SHA-256 de `contracts/api-v1/` entre `magatzem-api` y `magatzem` y verificar ausencia de cambios en `D:\Github\magatzem-api`.

**Dependencies:** T08, T11, T13

**Files likely touched:**
- `contracts/api-v1/`
- `docs/api-v1.md`
- `crates/magatzem-sync/src/contracts.rs`
- `crates/magatzem-sync/src/contract_check.rs`
- `crates/magatzem-desktop/tests/desktop_e2e_v1_tests.rs`

**Estimated scope:** M

---

## C04: Después de T12–T14 (Cierre de Fase 3 — Aplicación de Escritorio v1 Completa)
- [x] `contracts/api-v1/` coincide al 100% con la exportación final Fase 2 de `magatzem-api` y `contract_check` pasa íntegramente (Fase 1 + Fase 2)
- [x] `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo tree -d` y pureza de `magatzem-core` pasan con 0 errores y 0 advertencias
- [x] Los 4 momentos reales, Garage S3, Authentik PKCE, analítica, RBAC, «Por revisar» y auditorías `code-review` + `laws-of-ux` quedan aprobados sin hallazgos pendientes
- [ ] Revisión y aprobación final del usuario
