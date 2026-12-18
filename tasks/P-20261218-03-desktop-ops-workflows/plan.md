# P-20261218-03-desktop-ops-workflows: Fase 3 — Flujos Operativos de Escritorio (4 Momentos, Catálogo, Analítica y Admin)

**Status:** Completed (Approved — 2026-12-18)
**Created:** 2026-12-18
**Updated:** 2026-12-18
**Task list:** [todo.md](todo.md)
**Planes previos relacionados:** [P-20261217-01-client-foundation](../P-20261217-01-client-foundation/plan.md) (`Completed`), [P-20261218-01-sync-auth-garage](../P-20261218-01-sync-auth-garage/plan.md) (`Completed`), [P-20261218-02-api-authentik-alignment](../P-20261218-02-api-authentik-alignment/plan.md) (`Completed` — prerrequisito de entrada)

## Overview

Este plan cubre exclusivamente la fase operativa siguiente de escritorio para `magatzem` (Rust + GPUI `=0.3.0` + SQLite `WAL`/`BEGIN IMMEDIATE`) **una vez completado `P-20261218-02-api-authentik-alignment` hasta `T10`**. Por diseño, no duplica ninguna tarea que ya ejecuta `P-20261218-02-api-authentik-alignment` (OIDC PKCE contra goauthentik, `WorkspaceRole::Integration`, migración `0003_workspace_role_integration.sql`, `DecimalCoord`, `generatedAt`, `nextCursor`, `message` en recibos ni validación Fase 1).

El alcance cubre cuatro bloques ordenados (`T01`–`T14`) hasta dejar completa la aplicación de escritorio v1:

1. **Índice SQLite v4, Plegado Completo, Fotos, Navegación, Catálogo y Ficha de Detalle (`Phase 3A`, `T01`–`T05`):**
   - Migración `0004_movements_view_op_index.sql` (`uq_mov_ws_op_sub` con `batch_id` y `rfid_tag_id`).
   - Encolado `BEGIN IMMEDIATE` + plegado `local_intents` para traslados (`movementKind = "transfer_out"` + `targetLocationId`), ingresos con lote (`purchase_in` + `batchCode`/`expiresAt`), catálogo/ubicaciones/proveedores/Multi-UOM, plantillas (`ApplyStarterTemplate`), tags RFID y lotes, reconociendo entidades recién creadas offline en `local_intents` y exponiendo `role` + `permissions` en `DashboardBundle`/`DashboardData`.
   - Ingesta/caché segura de fotos locales en `magatzem-desktop` (`hardware.rs` + `Cargo.toml` con `sha2`/`hex`, separado del selector nativo `cx.prompt_for_paths` en UI) y descarga bajo demanda en `sync_worker.rs` (`MediaQueueWorker::ensure_cached_download`).
   - Barra de navegación adaptativa, formularios por `item_kind` con `FocusTarget` aislado de HID, Ficha de Detalle (Kardex, FEFO, cuarentena, traslados, RFID e ingreso compacto con lote/vencimiento) y composición multi-sección en `DesktopRootView`.
2. **Momento 2 (Conteo Rápido) e Incidencias `<10 s` con foto (`Phase 3B`, `T06`–`T08`):**
   - `SubmitCycleCount` (bloqueando `delta > 0` en `expirable_consumable` con `StorageError::BatchRequiredForPositiveAdjustment` e integrando deltas multi-ítem de `cycle_count_submit` en `read_folded_balance_parts` y `load_active_stock_deltas`) y `CreateIncident`/`ResolveIncident` con `depends_on_json` hacia `media_cache_queue`.
   - Vista Conteo Rápido 100% teclado (`Tab`/`Enter` + HID aislado por `FocusTarget`) con apertura del formulario «Ingresar lote con vencimiento» ante sobrante caducable, más flujo de Incidencia `<10 s` reutilizando la ingesta de fotos de `T04`.
3. **Momentos 3 y 4: Reposición por Proveedor + WhatsApp y Recepción a Ciegas (`Phase 3C`, `T09`–`T11`):**
   - Reutilización directa de `magatzem_core::whatsapp::{group_restock_by_supplier, format_whatsapp_order}` + `UomPackDisplay`, encolado `UpsertRestockOrder`/`SendRestockOrder`/`ReceiveRestockOrder` integrando deltas multi-ítem `restock_receive` y lotes en el plegado optimista, e incidencia `quantity_mismatch`.
   - Vista Reposición con copia al portapapeles (`cx.write_to_clipboard`) e impresión, y Vista Recepción a Ciegas (`blind_receiving = true` ocultando `requested_qty`, lote/caducidad solo en `expirable_consumable`, resumen de discrepancias al confirmar).
4. **Analítica, Plantillas, Admin *online-only*, Re-vendoring Fase 2 y E2E (`Phase 3D`, `T12`–`T14`):**
   - Clientes HTTP *online-only* en `magatzem-sync` y puente en `sync_worker.rs` para 4 KPIs/ABC/ROP-EOQ, miembros RBAC, `integration_tokens` y lookup/alta/edición RFID (`GET /v1/rfid/tags/{epc}`, `POST /v1/rfid/tags`, `PATCH /v1/rfid/tags/{tagId}` — sin ruta inventada `GET /v1/rfid/tags`).
   - Vistas de Analítica + selector de Plantillas Iniciales y Administración (`Owner`-only, secreto de token mostrado una sola vez y nunca guardado en SQLite/`Debug`, jamás `WorkspaceRole::Integration` como `Owner`).
   - Re-vendoring final de `contracts/api-v1/` tras cerrar Fase 2 en `magatzem-api` (incluyendo `clientId` opcional automático en `AuthPublicConfigDto`), validación completa Fase 1 + Fase 2 en `contract_check.rs`, suite E2E integral y auditoría `code-review` + `laws-of-ux`.

### Alcance explícitamente fuera de este plan (diferido a Fase 4)

- Crate móvil `crates/magatzem-mobile` (`gpui-mobile`, Android Kotlin `CameraX`/ML Kit/`NfcAdapter`, iOS Swift `AVFoundation`/`CoreNFC`).
- Hardware RFID UHF físico real (lectores Zebra/arcos UHF) o despliegues en producción.
- Cualquier modificación dentro del repositorio hermano `magatzem-api` o de archivos pertenecientes al plan activo `P-20261218-02-api-authentik-alignment`.

## Source of Truth

- Guía e invariantes del repositorio: [AGENTS.md](../../AGENTS.md)
- Reglas de planificación y checks arquitectónicos: [tasks/README.md](../README.md)
- Índice de documentación y gobernanza de contratos: [docs/README.md](../../docs/README.md)
- Fuente de verdad funcional (4 momentos, `item_kind`, FEFO, WhatsApp, 4 KPIs): [docs/investigacion-inicial.md](../../docs/investigacion-inicial.md)
- Arquitectura de crates, `HardwareBridge`, Garage y Sync: [docs/architecture.md](../../docs/architecture.md)
- Esquema PostgreSQL y SQLite local (`*_view`, `sync_outbox`, `local_intents`, `media_cache_queue`): [docs/database-schema.md](../../docs/database-schema.md)
- Contrato REST v1 y acciones de sincronización: [docs/api-v1.md](../../docs/api-v1.md)
- Contratos autoritativos vendoreados: [contracts/api-v1/README.md](../../contracts/api-v1/README.md)
- Skills activas: [gpui-rust](../../.agents/skills/gpui-rust/SKILL.md), [laws-of-ux](../../.agents/skills/laws-of-ux/SKILL.md), [docs-first-framework-code](../../.agents/skills/docs-first-framework-code/SKILL.md), [minimal-code](../../.agents/skills/minimal-code/SKILL.md), [code-review](../../.agents/skills/code-review/SKILL.md).

### Toolchain y referencias oficiales verificadas (`docs-first-framework-code`)

- **Comando verificado de compilación, pruebas y lint bajo MSVC BuildTools (`CARGO_HOME=D:\.cargo` en PowerShell 5.1):**
  `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- **Crates fijados en `Cargo.toml` / `Cargo.lock` (preservar sin introducir `aws-lc-rs` ni Tokio adicional):**
  - `gpui = "=0.3.0"` / `gpui_platform = "=0.3.0"` — https://docs.rs/gpui/0.3.0 | https://gpui.rs/docs/concepts/async/ | https://docs.rs/gpui/0.3.0/gpui/struct.FocusHandle.html | https://docs.rs/gpui/0.3.0/gpui/struct.FontFeatures.html | https://docs.rs/gpui/0.3.0/gpui/struct.App.html#method.write_to_clipboard
  - `rusqlite = "=0.44.0"` (`features = ["bundled"]`, `TransactionBehavior::Immediate`) — https://docs.rs/rusqlite/0.44.0/rusqlite/enum.TransactionBehavior.html
  - `ureq = "=3.6.0"` (`TlsProvider::NativeTls`, `http_status_as_error(false)`) — https://docs.rs/ureq/3.6.0/ureq/
  - `keyring = "=3.6.3"`, `sha2 = "=0.11.3"`, `hex = "=0.4.3"`, `url = "=2.5.9"`, `smol = "=2.0.2"`, `uuid = "=1.29.3"`, `chrono = "=0.4.46"`.

## Architecture Decisions

1. **Línea base de entrada (`P-20261218-02-api-authentik-alignment` `Completed`, esquema SQLite v3):**
   Este plan asume completada la migración `0003_workspace_role_integration.sql`, el flujo OIDC PKCE `S256` contra goauthentik, `WorkspaceRole::Integration`, el selector multi-workspace y el avance correcto por `nextCursor` en `SyncEngine`.
2. **DAG limpio de crates y fronteras estrictas (sin monorepo):**
   - `magatzem-core`: 100% puro (sin GPUI, SQLite, red, `getrandom`, `chrono/clock` ni `windows-link`). Se reutilizan `stock.rs`, `uom.rs`, `fefo.rs`, `cycle_count.rs` y `whatsapp.rs` (`group_restock_by_supplier`, `format_whatsapp_order`, `UomPackDisplay`).
   - `magatzem-storage`: único dueño de SQLite (`WAL`, `foreign_keys = ON`, `BEGIN IMMEDIATE`). Ninguna vista o acción UI modifica `*_view`; toda mutación offline escribe únicamente en `sync_outbox` + `local_intents` (+ `media_cache_queue` con `depends_on_json`). Expone `StorageError::BatchRequiredForPositiveAdjustment`.
   - `magatzem-sync`: único dueño de HTTPS `/v1`, Garage presigned S3 (`MediaQueueWorker`) y llamadas *online-only*. Jamás almacena tokens secretos en SQLite ni tiene credenciales PostgreSQL/Garage.
   - `magatzem-ui`: vistas GPUI adaptativas independientes por sección (`navigation.rs`, `catalog_view.rs`, `item_detail.rs`, `cycle_count_view.rs`, `incidents_view.rs`, `restock_view.rs`, `receiving_view.rs`, `analytics_view.rs`, `workspace_admin_view.rs`) y trait `HardwareBridge`, con cero imports de `gpui_platform`, `rusqlite`, `ureq`, `magatzem-sync` o `smol`. Expone `role` y `permissions` en `DashboardData`.
   - `magatzem-desktop`: implementa `DesktopHardwareBridge`, añade `sha2` + `hex` del workspace a `magatzem-desktop/Cargo.toml` para validar MIME/tamaño/SHA-256 y copiar fotos locales en `cx.background_spawn` (separado del diálogo nativo `cx.prompt_for_paths` en hilo UI), canaliza descargas de fotos e invitaciones *online-only* exclusivamente mediante `SyncWorkerHandle` (`sync_worker.rs`), y compone las vistas bajo `DesktopRootView` (`shell.rs`).
3. **Migración SQLite `0004_movements_view_op_index.sql` (`T01`):**
   `0001_init.sql` define `uq_mov_ws_op_sub` en `movements_view` sin `batch_id` ni `rfid_tag_id`. La migración `0004_movements_view_op_index.sql` recrea de forma idempotente `uq_mov_ws_op_sub` dentro de `BEGIN IMMEDIATE` incluyendo `COALESCE(batch_id, '')` y `COALESCE(rfid_tag_id, '')` (y actualiza `migrations.rs` esperando 4 migraciones aplicadas).
4. **Contrato exacto de movimientos, traslados y plegado optimista unificado en `local_intents`:**
   - **Wire contract de `RecordMovement` (`contracts/api-v1/schemas.json`):** `RecordMovementPayload` incluye `target_location_id`, `batch_code`, `expires_at`, `unit_cost`, `unit_sale_price`, `currency` y `new_asset_status`. Un traslado entre ubicaciones envía **`movementKind = "transfer_out"`**, `qtyDelta < 0` y **`targetLocationId`** (jamás `"transfer"`, valor que no existe en `RecordMovementKind`). El ingreso con lote/vencimiento envía `movementKind = "purchase_in"`, `qtyDelta > 0`, `batchCode` y `expiresAt`.
   - **Plegado optimista único por `operation_id` (`0001_init.sql` PK en `local_intents`):**
     - `StockDeltaIntent` incorpora `target_location_id: Option<Uuid>` (más `batch_code`/`expires_at` opcionales cuando crea/mueve lote); tanto `read_folded_balance_parts` como `load_active_stock_deltas` restan en `location_id` y suman en `target_location_id` dentro de una sola fila `local_intents`.
     - Asimismo, `read_folded_balance_parts` y `load_active_stock_deltas` integran las líneas afectadas dentro de `cycle_count_submit` (`T06`) y `restock_receive` (`T09`) para que el tablero, la Ficha y las validaciones `-1` reflejen conteos y recepciones pendientes antes de sincronizar.
     - `ensure_active_item` y `ensure_active_entity` consultan tanto `*_view` como `local_intents` (`entity_upsert`) y devuelven las operaciones padre pendientes para encadenar `depends_on` automáticamente (permitiendo crear un artículo/ubicación offline y mover su stock o contar sin fallo `NotFound`).
     - `replace_conflict_for_retry` y `discard_conflict_operation` preservan todos los nuevos `intent_kind` sin re-enrutar ninguno fuera de `sync_outbox`.
   - **Alineación contractual Fase 2 antes de `T14`:** antes de implementar las payloads de operaciones Fase 2 (`ApplyStarterTemplate`, `RegisterRfidTag`, `UpdateRfidTag` en `T02`; `SubmitCycleCount`, `CreateIncident`, `ResolveIncident` en `T06`; `UpsertRestockOrder`, `SendRestockOrder`, `ReceiveRestockOrder` en `T09`), consultar en **modo solo lectura** los DTOs/contratos Fase 2 de `D:\Github\magatzem-api` (sin editar `magatzem-api`).
5. **Estrictamente *online-only* y rutas reales (`docs/api-v1.md` §2.1, §2.7, §2.8):**
   - Toda consulta *online-only* pasa por `SyncWorkerHandle` (`sync_worker.rs`) hacia `ApiHttpClient` (`magatzem-sync`): analítica (`GET /v1/analytics/weekly-kpis`, `GET /v1/analytics/abc`, `GET /v1/analytics/replenishment-recommendations`), miembros RBAC (`GET /v1/workspace/members`, `PUT /v1/workspace/members/{userId}/permissions`), `integration_tokens` (`GET/POST/DELETE /v1/integration-tokens`), lookup RFID (`GET /v1/rfid/tags/{epc}`) y creación/edición online si aplica (`POST /v1/rfid/tags`, `PATCH /v1/rfid/tags/{tagId}`). **No existe `GET /v1/rfid/tags`**: el listado completo de etiquetas proviene de `rfid_tags_view` (+ `local_intents` locales).
   - Offline usa los últimos permisos sincronizados en `workspace_context_view`. `WorkspaceRole::Integration` jamás se trata como `Owner`. El secreto de un `integration_token` se muestra una sola vez en modal de copia y jamás entra en SQLite ni `Debug`.
6. **Aplicación explícita de `laws-of-ux` y separación de foco HID:**
   - **Hick's Law & Progressive Disclosure:** formulario de `items` dinámico según `item_kind`; campos `batchCode` + `expiresAt` mostrados únicamente en `expirable_consumable` (Recepción, Conteo sobrante e Ingreso con lote).
   - **Miller's Law & Proximity:** en Conteo Rápido y Recepción, agrupar SKU, ubicación, saldo esperado (oculto cuando `blind_receiving = true`), entrada numérica y delta en vivo (`tabular-nums`).
   - **Fitts's Law & Doherty Threshold:** controles `>= 36px`, `Tab`/`Enter` en Conteo Rápido con `FocusTarget` explícito por campo para aislar entrada de texto/número del decodificador HID, feedback optimista `< 100ms` y cero I/O síncrono en hilo UI.
   - **No Color Alone & Sincronización Silenciosa:** cada estado combina ícono + texto + `tabular-nums`; el sync normal sigue silencioso.
7. **Archivos compartidos e integración ordenada:**
   - `crates/magatzem-storage/src/migrations/0004_movements_view_op_index.sql`, `migrations.rs` (`T01`).
   - `crates/magatzem-storage/src/{outbox.rs,queries.rs,error.rs,lib.rs}` (`T02` -> `T06` -> `T09`).
   - `crates/magatzem-desktop/{Cargo.toml,src/hardware.rs}` (`T04`, reutilizado por `T05` y `T08`).
   - `crates/magatzem-ui/src/{dashboard.rs,navigation.rs,lib.rs}` (`T03`, extendido en `T05`/`T07`/`T08`/`T10`/`T11`/`T13`).
   - `crates/magatzem-desktop/src/{sync_worker.rs,app_service.rs,shell.rs}` (`T04` -> `T05` -> `T08` -> `T11` -> `T12` -> `T13`).
   - `contracts/api-v1/*`, `docs/api-v1.md`, `crates/magatzem-sync/src/contract_check.rs` (`T14`).

## Dependency Order

```text
Prerrequisito: P-20261218-02-api-authentik-alignment (T01-T10 Completed, SQLite v3)
 │
 ▼
Phase 3A (Índice SQLite v4 + Plegado + Fotos + Navegación + Catálogo + Ficha):
  T01 (migración 0004 uq_mov_ws_op_sub con batch_id y rfid_tag_id)
    -> T02 (storage outbox/queries/error: transfer_out, lotes, entidades offline, role/perms, catálogo/RFID/plantillas)
    -> T03 (UI navegación + DashboardData role/perms + Catálogo/Ubicaciones/Proveedores adaptativos + FocusTarget)
  T02 -> T04 (hardware.rs ingesta foto SHA-256/MIME + Cargo.toml + sync_worker EnsureCachedMedia)
  T03, T04 -> T05 (UI Ficha Artículo Kardex/FEFO/cuarentena/IngresoLote + composición DesktopRootView) -> [C01]

Phase 3B (Momento 2 Conteo Rápido + Incidencias <10 s con foto):
  T05 -> T06 (storage outbox/queries: SubmitCycleCount + plegado multi-ítem + CreateIncident/ResolveIncident)
      -> T07 (UI Conteo Rápido 100% teclado Tab/Enter + HID + bloqueo delta>0 caducable -> IngresoLote)
      -> T08 (UI Incidencia <10 s + prompt_for_paths/foto T04 + format_storage_error + cableado desktop) -> [C02]

Phase 3C (Momentos 3 y 4: Reposición + WhatsApp y Recepción a Ciegas):
  T05 -> T09 (storage outbox/queries: sugerencias/órdenes/recepción a ciegas + plegado multi-ítem + WhatsApp core)
      -> T10 (UI Reposición por proveedor + copiar WhatsApp clipboard + vista imprimible)
      -> T11 (UI Recepción a ciegas + lote/caducidad condicional + discrepancias + cableado desktop) -> [C03]

Phase 3D (Analítica, Plantillas, Admin RBAC/RFID online-only, Re-vendoring Fase 2 y E2E):
  T04 -> T12 (magatzem-sync endpoints online-only + comandos/eventos SyncWorkerHandle analítica/RBAC/tokens/RFID EPC)
  T05, T12 -> T13 (UI Analítica 4 KPIs/ABC/ROP-EOQ/Plantillas + Admin RBAC Owner/tokens/RFID + cableado desktop)
  T08, T11, T13 -> T14 (re-vendoring contracts Fase 2 + clientId opcional + contract_check completo + E2E + auditoría) -> [C04]
```

## Task List

### Phase 3A: Índice SQLite v4, Plegado, Fotos, Catálogo Adaptativo y Ficha Kardex/FEFO
- [x] T01: Añadir migración SQLite `0004_movements_view_op_index.sql` (`uq_mov_ws_op_sub` con `batch_id` y `rfid_tag_id`)
- [x] T02: Ampliar `magatzem-storage` (`outbox.rs`, `queries.rs`, `error.rs`) para traslados `transfer_out`, lotes, entidades offline encadenadas, `role`/`permissions`, catálogo, plantillas y RFID
- [x] T03: Implementar navegación (`navigation.rs`), `role`/`permissions` en `DashboardData` y vistas adaptativas Catálogo/Ubicaciones/Proveedores (`catalog_view.rs`) en `magatzem-ui`
- [x] T04: Implementar ingesta segura de fotos locales (`hardware.rs`, `sha2`/`hex`) y descarga bajo demanda en `sync_worker.rs`
- [x] T05: Implementar Ficha de Detalle (`item_detail.rs` con Kardex, FEFO, cuarentena e ingreso con lote) y composición multi-sección en `magatzem-desktop`

### C01: Después de T01–T05 (Esquema v4, Fotos, Catálogo adaptativo y Ficha Kardex/FEFO verificados)
- [x] `0004_movements_view_op_index.sql` proyecta splits FEFO multi-lote y ráfagas RFID multi-tag sin colisiones `UNIQUE`
- [x] Traslados (`transfer_out`), altas offline encadenadas, fotos en `media_cache_queue` (`depends_on_json`) y Ficha FEFO/Kardex funcionan sin mutar `*_view`
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Revisión y aprobación del usuario

### Phase 3B: Momento 2 (Conteo Rápido) e Incidencias Rápidas (<10 s con foto)
- [x] T06: Implementar persistencia, plegado optimista multi-ítem y encolado offline de `SubmitCycleCount` y `CreateIncident`/`ResolveIncident` en `magatzem-storage`
- [x] T07: Construir vista GPUI de Conteo Rápido por ubicación (100% teclado `Tab`/`Enter` + HID + bloqueo sobrante `expirable_consumable`)
- [x] T08: Construir flujo de Incidencia Rápida (<10 s con foto vía `cx.prompt_for_paths` + `hardware.rs`), error tipado y cableado en `magatzem-desktop`

### C02: Después de T05–T08 (Conteo Rápido e Incidencias con foto verificados)
- [x] Conteo Rápido navega por teclado (`Tab`/`Enter`), pliega deltas offline y bloquea `delta > 0` en `expirable_consumable` hacia ingreso con lote/vencimiento
- [x] Incidencia rápida con foto local valida MIME/tamaño/SHA-256 en background y escribe `media_cache_queue` + `sync_outbox` sin requerir red
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Revisión y aprobación del usuario

### Phase 3C: Momentos 3 y 4 (Reposición + WhatsApp y Recepción a Ciegas)
- [x] T09: Implementar persistencia, plegado multi-ítem y encolado offline de reposición (`UpsertRestockOrder`/`SendRestockOrder`) y recepción a ciegas (`ReceiveRestockOrder`) en `magatzem-storage`
- [x] T10: Construir vista GPUI de Reposición por Proveedor con copia para WhatsApp (`magatzem-core::whatsapp`) e impresión
- [x] T11: Construir vista GPUI de Recepción a Ciegas (`blind_receiving`) y cablear en `magatzem-desktop`

### C03: Después de T08–T11 (Reposición WhatsApp y Recepción a Ciegas verificados)
- [x] Sugerencias agrupadas por proveedor generan texto limpio de WhatsApp al portapapeles (`cx.write_to_clipboard`)
- [x] Recepción a ciegas oculta `requested_qty` en captura, exige lote/caducidad solo en `expirable_consumable`, pliega entradas optimistas y calcula discrepancias al confirmar
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Revisión y aprobación del usuario

### Phase 3D: Analítica, Plantillas, Admin *online-only*, Re-vendoring Fase 2 y E2E Integral
- [x] T12: Implementar clientes HTTP *online-only* en `magatzem-sync` y comandos/eventos en `sync_worker.rs` (Analítica, RBAC, tokens y lookup EPC RFID)
- [x] T13: Construir vistas GPUI de Analítica (4 KPIs/ABC/ROP-EOQ + Plantillas Iniciales) y Administración *online-only* (RBAC `Owner`, tokens, RFID) y cablear en `magatzem-desktop`
- [x] T14: Re-vendorear `contracts/api-v1/` (Fase 2), soportar `clientId` opcional, validar contrato completo, probar E2E integral y auditar `code-review` + `laws-of-ux`

### C04: Después de T12–T14 (Cierre de Fase 3 — Aplicación de Escritorio v1 Completa)
- [x] `contracts/api-v1/` coincide al 100% con la exportación final Fase 2 de `magatzem-api` y `contract_check` pasa íntegramente (Fase 1 + Fase 2)
- [x] `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo tree -d` y pureza de `magatzem-core` pasan con 0 errores y 0 advertencias
- [x] Los 4 momentos reales, Garage S3, Authentik PKCE, analítica, RBAC, «Por revisar» y auditorías `code-review` + `laws-of-ux` quedan aprobados sin hallazgos pendientes
- [ ] Revisión y aprobación final del usuario

## Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Colisión `UNIQUE` en `movements_view` al proyectar splits FEFO multi-lote o ráfagas RFID multi-tag | High | Añadir en `T01` la migración `0004_movements_view_op_index.sql` incluyendo `COALESCE(batch_id, '')` y `COALESCE(rfid_tag_id, '')` en `uq_mov_ws_op_sub`. |
| Desajuste wire en `RecordMovement` (`"transfer"` inexistente vs `"transfer_out"`) o pérdida de plegado optimista en traslados/conteos/recepciones | High | `T02` amplía `RecordMovementPayload` y `StockDeltaIntent` (`target_location_id`) con `"transfer_out"` exacto; `T06`/`T09` integran `cycle_count_submit` y `restock_receive` en `read_folded_balance_parts` + `load_active_stock_deltas`. |
| Fuga de foco entre formularios/campos numéricos de Conteo Rápido y lector HID USB/Bluetooth | High | Extender `FocusTarget` explícito por vista y campo activo en `T03`/`T05`/`T07`; desactivar captura rápida HID cuando un campo de texto/número tiene el foco. |
| Bloqueo del hilo UI de GPUI al seleccionar/copiar fotos locales o ejecutar llamadas *online-only* | High | Separar diálogo UI `cx.prompt_for_paths` de ingesta/hashing en `cx.background_spawn` (`T04`), y ejecutar descargas/analítica/RBAC vía `SyncWorkerHandle` (`T04`/`T12`). |
| Deriva temporal con contratos Fase 2 de `magatzem-api` mientras ambos repos avanzan en paralelo | Medium | Leer en modo solo lectura los DTOs/contratos Fase 2 de `D:\Github\magatzem-api` antes de `T02`/`T06`/`T09` y re-vendorear `contracts/api-v1/` completo en `T14`. |
| Introducción accidental de `aws-lc-rs` o dependencias impuras en `magatzem-core` | Medium | Usar `sha2` y `hex` ya fijados en `Cargo.lock` solo en `magatzem-desktop` (`T04`), verificando `cargo tree -d` y `cargo tree -p magatzem-core`. |

## Open Questions

1. **Procesamiento de fotos locales en escritorio (`T04`):** confirmado aceptar imágenes locales (`JPEG`/`PNG`/`WebP`) seleccionadas por `cx.prompt_for_paths`, validando formato, tamaño máximo y SHA-256 en background hacia `media_cache/` sin añadir recompresión nativa ni `image` crate (salvo que más adelante desees redimensionar en cliente).
2. **Sincronización con `magatzem-api` antes de `T14`:** verificar que `magatzem-api` cerró su `P-20261218-01-api-phase2-operations` y ejecutó `go run ./cmd/export-contracts --check` antes de iniciar `T14`.
