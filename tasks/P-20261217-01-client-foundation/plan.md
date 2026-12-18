# P-20261217-01-client-foundation: Fundación del Cliente Magatzem (Escritorio Primero, Preparado para Móvil)

**Status:** In progress
**Created:** 2026-12-17
**Updated:** 2026-12-18
**Task list:** [todo.md](todo.md)

## Overview

Construir la base modular del cliente `magatzem` en **Rust + GPUI + SQLite** con enfoque escritorio primero (Windows, macOS y Linux) y arquitectura preparada para la futura incorporación de móvil (`magatzem-mobile`), manteniendo total aislamiento frente a `magatzem-api` (sin monorepo).

El resultado observable de esta Fase 1 es:
1. Un workspace Cargo reproducible con versiones exactas fijadas en `Cargo.toml` y `Cargo.lock` (`crates/magatzem-core`, `crates/magatzem-storage`, `crates/magatzem-sync`, `crates/magatzem-ui`, `crates/magatzem-desktop`).
2. Dominio puro validado por pruebas unitarias en `magatzem-core` (`item_kind`, semáforo de existencias, reposición sugerida, Multi-UOM entero, FEFO automático y ventanas de caducidad, reglas de conteo cíclico y formateador WhatsApp).
3. Motor *offline-first* en SQLite (`magatzem-storage`) con `WAL`, `foreign_keys = ON`, `synchronous = NORMAL`, `busy_timeout = 5000`, transacciones `BEGIN IMMEDIATE`, separación estricta entre vistas aceptadas (`*_view`) e intenciones locales (`sync_outbox`, `local_intents`, `media_cache_queue`) y pruebas de persistencia tras reinicio.
4. Primera ventana funcional de escritorio en GPUI (`magatzem-ui` + `magatzem-desktop`) con el esqueleto del **Tablero de Estado Diario**, acciones `-1`/`+1` completamente *offline* sobre SQLite ejecutadas fuera del hilo UI, y el trait público `HardwareBridge` con decodificador HID de escritorio.

### Alcance incluido vs. excluido

- **Incluido en Fase 1:** workspace de 5 crates, pruebas tempranas de arranque/render GPUI `0.3.0`, dominio puro, persistencia local SQLite + resolución local de conflictos simulados hacia «Por revisar», trait `HardwareBridge` + soporte HID básico y ventana del Tablero Diario con `-1`/`+1` offline.
- **Fuera de alcance en Fase 1:**
  - Crate `crates/magatzem-mobile` (`gpui-mobile`, Android `CameraX`/ML Kit/`NfcAdapter`, iOS `AVFoundation`/`CoreNFC`) — diferido para no crear módulos vacíos; `HardwareBridge` ya deja el contrato desacoplado.
  - Transporte HTTPS real contra `magatzem-api`, autenticación JWT/refresh, subida/descarga real a Garage S3, SSE `/v1/sync/stream` y verificación contra `contracts/api-v1/` vendored (cuando `magatzem-api` los exporte).
  - Migraciones o conexiones directas a PostgreSQL en `magatzem-api` (incluyendo la variable `DATABASE_URL` del `.env` de `magatzem-api`, que permanece exclusivamente en el repositorio servidor).
  - Pantallas completas de Conteo Rápido por ubicación, Recepción a Ciegas, Detalle/Kardex/Cuarentena, 4 KPIs semanales e ingesta RFID.

## Source of Truth

### Especificación del repositorio `magatzem`
- Guía de arquitectura e invariantes: [AGENTS.md](../../AGENTS.md)
- Reglas de planificación y checklist de planes: [tasks/README.md](../README.md)
- Índice de documentación y gobernanza de contratos: [docs/README.md](../../docs/README.md)
- Investigación funcional y reglas de almacén: [docs/investigacion-inicial.md](../../docs/investigacion-inicial.md)
- Arquitectura de dos repositorios y crates Rust: [docs/architecture.md](../../docs/architecture.md)
- Esquema físico PostgreSQL + SQLite local: [docs/database-schema.md](../../docs/database-schema.md)
- Contrato REST v1, errores y sync: [docs/api-v1.md](../../docs/api-v1.md)

### Toolchain y dependencias oficiales verificadas (`docs-first-framework-code`)
- **Toolchain local detectado:** `rustc 1.100.1 (20ddd0171 2026-11-25)`, `cargo 1.100.1 (3acc79c0c 2026-11-05)`, target `stable-x86_64-pc-windows-msvc`.
- **Compilación nativa Windows MSVC detectada:** `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat`.
- **Versiones exactas a fijar en `Cargo.toml` / `Cargo.lock`:**
  - `gpui = "=0.3.0"` — https://docs.rs/gpui/0.3.0 | https://gpui.rs/docs/concepts/overview/
  - `gpui_platform = "=0.3.0"` — https://docs.rs/gpui_platform/0.3.0 | https://gpui.rs/docs/installation/ | https://gpui.rs/docs/reference/versioning/
  - `gpui` en Windows (Win32 + Direct3D 11 + DirectWrite, debug sin `fxc.exe`, release con `fxc.exe`/`GPUI_FXC_PATH`) — https://gpui.rs/docs/platforms/windows/
  - Ejecución no bloqueante en GPUI (`cx.background_spawn`, `cx.spawn`, `this.update`, `cx.notify`) — https://gpui.rs/docs/concepts/async/
  - Pruebas *headless* en GPUI (`#[gpui::test]`, `TestAppContext`, `VisualTestContext`, feature `test-support`) — https://gpui.rs/docs/concepts/testing/
  - Cifras tabulares en GPUI (`gpui::FontFeatures` con `tnum`) — https://docs.rs/gpui/0.3.0/gpui/struct.FontFeatures.html
  - `rusqlite = "=0.44.0"` (`features = ["bundled"]`, `TransactionBehavior::Immediate`) — https://docs.rs/rusqlite/0.44.0/rusqlite/struct.Connection.html | https://docs.rs/rusqlite/0.44.0/rusqlite/enum.TransactionBehavior.html
  - `uuid = "=1.29.3"` (`features = ["v7", "serde"]`)
  - `chrono = "=0.4.46"` (`features = ["clock", "std", "serde"]`)
  - `serde = "=1.0.230"` (`features = ["derive"]`)
  - `serde_json = "=1.0.157"`
  - `thiserror = "=2.0.21"`

## Architecture Decisions

### 1. Propiedad de Crates e Interfaces Públicas
| Crate | Responsabilidad en Fase 1 | Dependencias prohibidas |
|---|---|---|
| `magatzem-core` | Tipos de dominio (`item_kind`, `counting_unit`, `movement_kind`, `capture_method`, `rfid_tags`, `asset_status`), semáforo, reposición, Multi-UOM, FEFO, conteo cíclico y formateador WhatsApp | GPUI, SQLite, red HTTP, SDKs de plataforma |
| `magatzem-storage` | Conexión SQLite (`WAL`, `foreign_keys = ON`), migración v1, escrituras `BEGIN IMMEDIATE`, `sync_outbox`, `local_intents`, `media_cache_queue`, proyector `*_view` y consultas plegadas | GPUI, clientes HTTP |
| `magatzem-sync` | Tipos de sincronización alineados con `api-v1` (códigos de error, recibos `applied`/`conflict`/`rejected`, contratos de push/pull de estado) listos para transporte HTTPS en Fase 2 | GPUI, acceso a PostgreSQL o claves Garage S3 |
| `magatzem-ui` | Trait público `HardwareBridge` (`ScanEvent`, `PhotoCaptureRequest`, `PrintLabelRequest`, `HardwareCapabilities`), tema visual y vista GPUI del Tablero de Estado Diario | FFI directo de OS/Kotlin/Swift, `gpui_platform`, SQL directo |
| `magatzem-desktop` | Punto de entrada `gpui_platform::application().run(...)`, servicio asíncrono que conecta `magatzem-ui` con `magatzem-storage`, implementador HID de escritorio para `HardwareBridge` | Lógica de negocio duplicada o SQL crudo fuera de `magatzem-storage` |

*Nota:* `magatzem-mobile` se omite en Fase 1 según la regla de no crear módulos vacíos; toda interacción de hardware en `magatzem-ui` entra exclusivamente por `HardwareBridge`.

### 2. Garantías Offline-First y Persistencia ante Reinicios
- **Operación sin red:** toda lectura del Tablero de Estado Diario, búsqueda/filtros por ubicación o `item_kind`, cálculo de alertas/FEFO/conteo/WhatsApp, registro de deltas `-1`/`+1` y encolado local de fotos (`media_cache_queue` con `media_id` UUIDv7) funcionan sin conexión.
- **Datos locales requeridos:** las tablas proyectadas `workspace_context_view`, `locations_view`, `suppliers_view`, `items_view`, `item_uoms_view`, `stock_balances_view` y `batches_view` proveen la línea base aceptada.
- **Durabilidad:** cada conexión SQLite ejecuta `PRAGMA journal_mode = WAL;`, `PRAGMA foreign_keys = ON;`, `PRAGMA synchronous = NORMAL;` y `PRAGMA busy_timeout = 5000;`. Toda escritura local abre `TransactionBehavior::Immediate` (`BEGIN IMMEDIATE`) para confirmar atómicamente `sync_outbox` + `local_intents` (y `media_cache_queue` cuando haya adjunto).
- **Integridad de proyección:** las acciones de UI jamás escriben en tablas `*_view`. Las lecturas del tablero pliegan `*_view` + `local_intents` donde `active = 1`. Si un recibo de `sync` marca `conflict` o `rejected`, `local_intents.active` pasa a `0` (deteniendo el plegado optimista) mientras `sync_outbox` conserva el registro para mostrarlo en **«Por revisar»**.

### 3. Frontera de Dos Repositorios y Contrato `api-v1`
- `magatzem-api` conserva la autoridad exclusiva sobre PostgreSQL (incluida la variable `DATABASE_URL` de su `.env`), las migraciones del servidor, Garage S3 y la generación de `contracts/api-v1/`.
- `magatzem` encola operaciones mediante deltas idempotentes (`qtyDelta` con `operation_id` UUIDv7, nunca sobrescribiendo totales absolutos), incluye `expectedVersion` en mutaciones de metadatos y encadena dependencias (`depends_on_json`) cuando una mutación referencia un `media_id` aún pendiente de subida/confirmación.
- La autorización *offline* usa los últimos permisos vigentes recibidos en `workspace_context_view` (`inventory_read`, `inventory_use`, `inventory_manage`, `analytics_read`). La edición de permisos y los tokens de integración son *online-only*.

### 4. Gobernanza GPUI `0.3.0` y Ejecución No Bloqueante
- `gpui = "=0.3.0"` y `gpui_platform = "=0.3.0"` se fijan juntos para evitar tipos duplicados de `App`/`Window` (verificable con `cargo tree -d`).
- Ninguna consulta SQLite ni lectura de disco corre en el hilo principal de GPUI: `magatzem-desktop` ejecuta I/O en `cx.background_spawn(...)`, espera resultados desde `cx.spawn(...)` y refresca la vista con `this.update(cx, |view, cx| { ... cx.notify(); })`.

### 5. Decisiones UX (`laws-of-ux`) para el Tablero Diario y `-1`/`+1`
- **Doherty Threshold:** al pulsar `-1` o `+1`, el tablero aplica feedback optimista inmediato en memoria (`< 100 ms`) y persiste la intención en segundo plano sobre SQLite; si SQLite rechaza (p. ej. saldo resultante `< 0` o falta de permiso `inventory_use`), revierte el estado optimista y muestra aviso claro.
- **Fitts's Law:** los botones `-1` y `+1` mantienen un área táctil/clicable mínima de `36px × 36px` con separación explícita al extremo derecho de cada fila para evitar pulsaciones erróneas.
- **Hick's Law y Chunking (Miller's Law):** banda superior compacta de alertas accionables (*Agotados*, *Bajo mínimo*, *Por vencer 30d*, y *Por revisar* visible solo cuando existen conflictos) + barra rápida de búsqueda y filtros por ubicación/`item_kind`.
- **Von Restorff Effect y Serial Position:** izquierda para identidad/ubicación/semáforo (siempre **texto + ícono**, nunca solo color), centro-derecha para cantidad y umbral con `tabular-nums` (`gpui::FontFeatures`), extremo derecho para `-1`/`+1`. La sincronización normal permanece silenciosa.

### 6. Verificaciones Acotadas y Prerrequisitos de Paralelismo
- **Verificaciones dentro de Fase 1:** pruebas unitarias puras en `magatzem-core`, pruebas de persistencia tras cierre/reapertura de archivo SQLite + simulación de fallos de API/Garage (`INSUFFICIENT_STOCK`, `VERSION_CONFLICT`, `media_cache_queue` `failed`) en `magatzem-storage`, y pruebas *headless* `#[gpui::test]` en `magatzem-ui` / `magatzem-desktop`.
- **Fuera de verificación en Fase 1:** servidor `magatzem-api` en vivo, Garage S3 real y lectores físicos Bluetooth/NFC/cámara móvil.
- **Contratos compartidos a congelar antes de tareas paralelas:**
  - `Cargo.toml`, `Cargo.lock` y `crates/magatzem-core/src/types.rs` (dueño: `T01`).
  - `crates/magatzem-sync/src/lib.rs` (códigos de error y estados de recibo/outbox, dueño: `T02`).
  - `crates/magatzem-storage/src/migrations/0001_init.sql` (esquema SQLite local v1, dueño: `T09`).
  - `crates/magatzem-ui/src/hardware.rs` (trait `HardwareBridge`, dueño: `T12`).

## Dependency Order

```text
T01 (Cargo workspace + magatzem-core base)
 ├──> T02 (magatzem-storage + magatzem-sync esqueletos)
 │     └──> T03 (magatzem-ui + magatzem-desktop ventana GPUI 0.3.0 mínima)
 │           └──> [C01: Workspace compila y ventana GPUI arranca]
 │
 ├──> T04 (Semáforo y reposición) ──┐
 ├──> T05 (Multi-UOM entero)      ──┼──> [C02] ──> T07 (Conteo cíclico) ──┐
 └──> T06 (FEFO y vencimientos)   ──┘              T08 (WhatsApp)       ──┴──> [C03]
 │
 └──(tras C01 + T02)──> T09 (SQLite WAL + 0001_init.sql)
                         └──> T10 (BEGIN IMMEDIATE: outbox/intents/media)
                               └──> T11 (Proyector, plegado y persistencia tras reinicio)
                                     └──> [C04]
 │
 └──(tras C01)──> T12 (HardwareBridge + HID escritorio) ──┐
                   └──(tras C03 + C04 + T12)──> T13 (Tablero Diario GPUI)
                                                 └──> T14 (-1/+1 offline sobre SQLite asíncrono)
                                                       └──> [C05: Fin Fase 1]
```

*Regla operativa:* aunque tras `C01` existen ramas independientes (`T04`–`T08`, `T09`, `T12`), la ejecución mantendrá una sola tarea `In progress` a la vez salvo indicación explícita del usuario.

## Task List

### Phase 1A: Workspace Cargo y Prueba Temprana de GPUI `0.3.0`
- [x] T01: Inicializar workspace Cargo base con `magatzem-core`
- [x] T02: Incorporar crates `magatzem-storage` y `magatzem-sync` al workspace
- [x] T03: Configurar crates GPUI `magatzem-ui` y `magatzem-desktop`

### C01: Después de T01–T03 (Workspace y arranque GPUI en Windows)
- [x] `cargo tree -d` confirma una única versión de `gpui` (`0.3.0`) y `gpui_platform` (`0.3.0`)
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets` pasan bajo entorno MSVC
- [x] `magatzem-desktop` abre una ventana GPUI nativa y cierra limpiamente
- [x] Revisión y confirmación en checkpoint

### Phase 1B: Dominio Puro en `magatzem-core`
- [x] T04: Implementar semáforo de existencias y cálculo de reposición
- [x] T05: Implementar conversiones enteras Multi-UOM
- [x] T06: Implementar rotación FEFO automática y ventanas de caducidad

### C02: Después de T04–T06 (Núcleo de stock, Multi-UOM y FEFO)
- [x] Pruebas unitarias de `stock`, `uom` y `fefo` pasan sin dependencias de I/O ni GPUI
- [x] `cargo clippy --workspace --all-targets` pasa sin advertencias
- [x] Revisión y confirmación en checkpoint

### Phase 1B (continuación): Conteo Cíclico y WhatsApp
- [x] T07: Implementar reglas de conteo cíclico en `magatzem-core`
- [x] T08: Implementar formateador de reposición para WhatsApp

### C03: Después de T07–T08 (Suite completa de dominio puro)
- [x] Toda la suite `cargo test -p magatzem-core --locked` pasa cubriendo `item_kind`, semáforo, FEFO, Multi-UOM, conteo y WhatsApp
- [x] Ningún tipo de GPUI, `rusqlite` o red existe en `magatzem-core`
- [x] Revisión y confirmación en checkpoint

### Phase 1C: Motor Local-First SQLite en `magatzem-storage`
- [x] T09: Configurar conexión SQLite WAL y migración v1 de tablas
- [x] T10: Implementar escrituras atómicas `BEGIN IMMEDIATE` para outbox, intenciones y medios
- [x] T11: Implementar proyector de vistas, lectura plegada y pruebas tras reinicio

### C04: Después de T09–T11 (Persistencia offline y conflictos verificados)
- [x] Pruebas de persistencia tras cierre y reapertura de archivo SQLite en disco pasan (`WAL` + `BEGIN IMMEDIATE`)
- [x] Simulación de rechazo/conflicto (`INSUFFICIENT_STOCK`, `VERSION_CONFLICT`, fallo de medio) apaga `local_intents.active = 0` preservando «Por revisar»
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets` pasan
- [ ] Revisión y confirmación en checkpoint

### Phase 1D: `HardwareBridge` y Primera Ventana GPUI de Escritorio
- [ ] T12: Definir trait `HardwareBridge` y decodificador HID de escritorio
- [ ] T13: Construir vista GPUI del Tablero de Estado Diario
- [ ] T14: Conectar acciones `-1`/`+1` offline sobre SQLite asíncrono en escritorio

### C05: Después de T12–T14 (Cierre de Fase 1 de Fundación)
- [ ] Toda la suite `cargo test --workspace --locked` (incluyendo `#[gpui::test]` e integración local) pasa
- [ ] `cargo clippy --workspace --all-targets` pasa sin advertencias
- [ ] Ventana de escritorio abre el Tablero de Estado Diario, ejecuta `-1`/`+1` sin internet y conserva el saldo plegado tras reiniciar la app
- [ ] Revisión final del usuario para cerrar Fase 1

## Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Cambios de API en GPUI pre-1.0 (`0.3.0`) o duplicación de versiones en el árbol de dependencias | High | Fijar `gpui = "=0.3.0"` y `gpui_platform = "=0.3.0"` en `Cargo.toml`/`Cargo.lock`, verificar con `cargo tree -d` y consultar `https://gpui.rs/docs/` antes de implementar cada vista o evento |
| Entorno MSVC de Windows (`link.exe`, `libsqlite3-sys` bundled, `fxc.exe` en release) | High | Ejecutar compilación y pruebas cargando `C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat`; usar perfil debug en desarrollo y validar `GPUI_FXC_PATH` si se compila `--release` |
| Bloqueo del hilo UI de GPUI al leer o escribir en SQLite | High | Ejecutar toda operación de `magatzem-storage` dentro de `cx.background_spawn(...)` y notificar la UI con `this.update(cx, ...)` + `cx.notify()` |
| Desincronización entre plegado optimista y vistas aceptadas (`*_view`) | Medium | Prohibir escrituras UI sobre `*_view`; canalizar todo cambio por `sync_outbox` + `local_intents` y apagar `active = 0` ante conflicto o rechazo |
| Deriva con `contracts/api-v1/` antes de su exportación desde `magatzem-api` | Medium | Usar exactamente los nombres `camelCase`, enums y códigos de error especificados en `docs/api-v1.md` y `docs/database-schema.md` |
| Complejidad prematura de móvil (`magatzem-mobile`) en Fase 1 | Low | Postergar el crate móvil hasta cerrar `C05`, aislando capacidades nativas tras `HardwareBridge` en `magatzem-ui` |

## Open Questions

1. **Semilla local de demostración en primera apertura (`T14`):** ¿Confirmas incluir en `magatzem-desktop` (solo cuando la base SQLite local esté vacía en compilación de desarrollo o bajo un botón explícito) un juego mínimo de artículos de ejemplo para poder probar filtros, semáforo y `-1`/`+1` *offline* antes de conectar `magatzem-api`? *(Por defecto en el plan: sí, aislado en un helper explícito de arranque vacío para pruebas manuales).*
2. **Ubicación por defecto de la base SQLite en escritorio (`T14`):** ¿Confirmas almacenar la base local en `%LOCALAPPDATA%\magatzem\magatzem.db` (con override vía variable de entorno `MAGATZEM_DB_PATH` para pruebas e instancias aisladas)?
