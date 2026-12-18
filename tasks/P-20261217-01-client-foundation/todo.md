# Task List: P-20261217-01-client-foundation

**Plan:** [plan.md](plan.md)
**Updated:** 2026-12-18

## T01: Inicializar workspace Cargo base con `magatzem-core`

**Status:** Done

**Description:** Crear el manifiesto raíz del workspace Cargo y el crate puro `crates/magatzem-core` con los tipos base del dominio y sus enumeraciones alineadas a `api-v1` (`item_kind`, `counting_unit`, `movement_kind`, `capture_method`, `asset_status`, `rfid_tags`, permisos de workspace), fijando versiones exactas en `Cargo.toml` y generando `Cargo.lock` para habilitar las pruebas y el trabajo posterior del resto de crates.

**Acceptance criteria:**
- [x] `Cargo.toml` y `Cargo.lock` fijan versiones exactas para las dependencias compartidas (`serde`, `serde_json`, `uuid` con `v7`, `chrono`, `thiserror`) sin incluir dependencias de GPUI ni SQLite en `magatzem-core`.
- [x] `crates/magatzem-core/src/types.rs` define los tipos y enums serializables (`camelCase` / valores de dominio de `docs/api-v1.md` y `docs/database-schema.md`) con validación básica de invariantes (p. ej. `par_level >= min_stock`).
- [x] Las pruebas unitarias de serialización e invariantes en `magatzem-core` pasan con `cargo test`.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-core --locked`
- [x] Build or broader check: `cargo clippy -p magatzem-core --all-targets` *(comando completo de workspace se termina de fijar en T03)*
- [x] Manual check: Inspeccionar `Cargo.lock` y `crates/magatzem-core/Cargo.toml` para verificar ausencia de `gpui` y `rusqlite`.

**Dependencies:** None

**Files likely touched:**
- `Cargo.toml`
- `Cargo.lock`
- `crates/magatzem-core/Cargo.toml`
- `crates/magatzem-core/src/lib.rs`
- `crates/magatzem-core/src/types.rs`

**Estimated scope:** M

---

## T02: Incorporar crates `magatzem-storage` y `magatzem-sync` al workspace

**Status:** Done

**Description:** Añadir los crates `crates/magatzem-storage` (fijando `rusqlite = "=0.44.0"` con `features = ["bundled"]`) y `crates/magatzem-sync` (definiendo códigos de error `api-v1` y tipos de estado de sincronización/recibos `applied | conflict | rejected`) dentro del workspace Cargo para congelar la frontera entre persistencia local y cliente de sincronización sin acceso a PostgreSQL ni Garage S3.

**Acceptance criteria:**
- [x] `crates/magatzem-storage` depende únicamente de `magatzem-core`, `rusqlite`, `serde_json`, `uuid`, `chrono` y `thiserror` (cero dependencias de GPUI o HTTP).
- [x] `crates/magatzem-sync` define el catálogo de `ApiErrorCode` (`INSUFFICIENT_STOCK`, `VERSION_CONFLICT`, `BATCH_REQUIRED_FOR_POSITIVE_ADJUSTMENT`, `MEDIA_NOT_CONFIRMED`, etc.), `SyncOperationStatus` y `SyncOperationReceipt` alineados con `docs/api-v1.md`.
- [x] Ambos crates compilan y pasan pruebas unitarias básicas de mapeo de errores y apertura en memoria de SQLite.

**Verification:**
- [x] Focused tests: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage -p magatzem-sync --locked'`
- [x] Build or broader check: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo clippy --workspace --all-targets'`
- [x] Manual check: Confirmar en `Cargo.lock` que `rusqlite` resuelve a `0.44.0` con SQLite compilado (`bundled`).

**Dependencies:** T01

**Files likely touched:**
- `Cargo.toml`
- `crates/magatzem-storage/Cargo.toml`
- `crates/magatzem-storage/src/lib.rs`
- `crates/magatzem-sync/Cargo.toml`
- `crates/magatzem-sync/src/lib.rs`

**Estimated scope:** M

---

## T03: Configurar crates GPUI `magatzem-ui` y `magatzem-desktop`

**Status:** Done

**Description:** Incorporar `crates/magatzem-ui` (dependiendo únicamente de `gpui = "=0.3.0"` y `magatzem-core`) y `crates/magatzem-desktop` (dependiendo de `gpui = "=0.3.0"`, `gpui_platform = "=0.3.0"` y crates internos) con una ventana mínima de arranque verificada contra `https://gpui.rs/docs/installation/` y `https://gpui.rs/docs/platforms/windows/`, validando el toolchain gráfico y pruebas *headless* desde el inicio.

**Acceptance criteria:**
- [x] `magatzem-ui` no depende de `gpui_platform` ni de `magatzem-storage`, y `cargo tree -d` muestra cero copias duplicadas de `gpui` (`=0.3.0`).
- [x] `magatzem-desktop` inicializa la ventana raíz mediante `gpui_platform::application().run(...)` siguiendo la documentación oficial de GPUI `0.3.0`.
- [x] Un test *headless* `#[gpui::test]` con `feature = "test-support"` monta la vista raíz mínima y verifica su inicialización.

**Verification:**
- [x] Focused tests: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui -p magatzem-desktop --locked'`
- [x] Build or broader check: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo tree -d && cargo clippy --workspace --all-targets'`
- [x] Manual check: Ejecutar `cargo run -p magatzem-desktop --locked` bajo entorno MSVC y comprobar que la ventana GPUI nativa abre y responde en Windows.

**Dependencies:** T02

**Files likely touched:**
- `Cargo.toml`
- `crates/magatzem-ui/Cargo.toml`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-desktop/Cargo.toml`
- `crates/magatzem-desktop/src/main.rs`

**Estimated scope:** M

---

## C01: Después de T01–T03
- [x] `cargo tree -d` confirma una sola versión fijada de `gpui` (`0.3.0`) y `gpui_platform` (`0.3.0`)
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets` pasan bajo MSVC
- [x] `magatzem-desktop` abre una ventana GPUI nativa y cierra sin errores
- [x] Revisión del usuario completada

---

## T04: Implementar semáforo de existencias y cálculo de reposición

**Status:** Done

**Description:** Implementar en `magatzem-core` las reglas puras de estado de stock (`out_of_stock` si `current_qty == 0`, `low_stock` si `<= min_stock`, `ok` si `> min_stock`) y el cálculo de cantidad sugerida a pedir (`max(par_level - current_qty, 0)`), habilitando las alertas del Tablero de Estado Diario y el módulo de reposición.

**Acceptance criteria:**
- [x] La función de semáforo distingue correctamente `out_of_stock`, `low_stock` y `ok`, incluyendo el caso límite `min_stock == 0` y `current_qty == 0`.
- [x] El cálculo de reposición respeta la invariante `par_level >= min_stock` y devuelve `0` cuando el stock actual iguala o supera `par_level`.
- [x] Las pruebas unitarias cubren todos los casos límite sin saturaciones ni desbordamientos enteros.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-core --locked stock`
- [x] Build or broader check: `cargo clippy -p magatzem-core --all-targets`
- [x] Manual check: Revisar que `StockStatus` expone variante tipada independiente del color visual (cumpliendo regla de texto + ícono en UI).

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-core/src/stock.rs`
- `crates/magatzem-core/src/lib.rs`

**Estimated scope:** S

---

## T05: Implementar conversiones enteras Multi-UOM

**Status:** Done

**Description:** Implementar en `magatzem-core` la conversión exacta entre presentaciones (`item_uoms`: compra, almacenaje y despacho) y unidad base indivisible usando factores enteros estrictamente positivos (`factor_to_base > 0`) y aritmética verificada (`checked_mul`), evitando decimales imprecisos en movimientos de almacén.

**Acceptance criteria:**
- [x] Rechaza `factor_to_base <= 0` o desbordamientos aritméticos con un error tipado de dominio.
- [x] Convierte cantidades de empaque a unidades base y calcula descomposición entera (`cajas + unidades sueltas`) con pruebas unitarias deterministas.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-core --locked uom`
- [x] Build or broader check: `cargo clippy -p magatzem-core --all-targets`
- [x] Manual check: Verificar casos de caja máster de 50 unidades y detección de overflow en cantidades extremas.

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-core/src/uom.rs`
- `crates/magatzem-core/src/lib.rs`

**Estimated scope:** XS

---

## T06: Implementar rotación FEFO automática y ventanas de caducidad

**Status:** Done

**Description:** Implementar en `magatzem-core` el cálculo determinista de bandas de caducidad respecto a la fecha civil local de la cuenta (`expired`, `expiring_30d`, `expiring_60d`, `expiring_90d`, `valid`) y el algoritmo de asignación FEFO automática (`expires_at ASC, id ASC`) para salidas rápidas sobre lotes activos no vencidos ni en cuarentena.

**Acceptance criteria:**
- [x] Clasifica correctamente días restantes `< 0` (`expired`), `0..=30` (`expiring_30d`), `31..=60` (`expiring_60d`), `61..=90` (`expiring_90d`) y `> 90` (`valid`) respecto a `local_civil_date`.
- [x] La selección FEFO excluye lotes `quarantined`, `depleted`, `qty_remaining == 0` y vencidos (`expires_at < local_civil_date`), consumiendo en orden `expires_at ASC, id ASC` en múltiples lotes si hace falta.
- [x] Devuelve error explícito de stock insuficiente si los lotes elegibles no cubren la cantidad solicitada.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-core --locked fefo`
- [x] Build or broader check: `cargo clippy -p magatzem-core --all-targets`
- [x] Manual check: Verificar en `tests/fefo_tests.rs` desempate por `id ASC` cuando dos lotes vencen el mismo día.

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-core/src/fefo.rs`
- `crates/magatzem-core/src/lib.rs`
- `crates/magatzem-core/tests/fefo_tests.rs`

**Estimated scope:** S

---

## C02: Después de T04–T06
- [x] Pruebas unitarias de `stock`, `uom` y `fefo` pasan en `magatzem-core`
- [x] `cargo clippy --workspace --all-targets` pasa sin advertencias
- [x] Revisión del usuario completada

---

## T07: Implementar reglas de conteo cíclico en `magatzem-core`

**Status:** Done

**Description:** Implementar en `magatzem-core` la validación y cálculo de líneas de conteo cíclico (`delta = counted_qty - system_qty_snapshot`), aplicando la regla crítica de integridad que bloquea ajustes positivos ciegos (`delta > 0`) en artículos `expirable_consumable` y los redirige al flujo de ingreso con lote y caducidad (`pending_batch_intake`).

**Acceptance criteria:**
- [x] Calcula `unchanged` cuando `delta == 0` y `adjusted` para `consumable` o `reusable_asset`, así como mermas (`delta < 0`) en `expirable_consumable`.
- [x] Bloquea ajustes positivos (`delta > 0`) en `expirable_consumable` sin lote/vencimiento devolviendo resolución `pending_batch_intake` y el código equivalente a `BATCH_REQUIRED_FOR_POSITIVE_ADJUSTMENT`.
- [x] Pruebas unitarias verifican las tres naturalezas (`consumable`, `expirable_consumable`, `reusable_asset`) y cantidades negativas inválidas (`counted_qty < 0`).

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-core --locked cycle_count`
- [x] Build or broader check: `cargo clippy -p magatzem-core --all-targets`
- [x] Manual check: Revisar que el resultado expone claramente la acción requerida para la UI de Conteo Rápido.

**Dependencies:** T04, T06

**Files likely touched:**
- `crates/magatzem-core/src/cycle_count.rs`
- `crates/magatzem-core/src/lib.rs`

**Estimated scope:** S

---

## T08: Implementar formateador de reposición para WhatsApp

**Status:** Done

**Description:** Implementar en `magatzem-core` la agrupación de artículos sugeridos por proveedor habitual y el formateador determinista de texto plano listo para copiar y enviar por WhatsApp, incluyendo nombre de proveedor, SKUs, cantidades sugeridas y unidad práctica/empaque.

**Acceptance criteria:**
- [x] Agrupa únicamente líneas con `suggested_qty > 0` por `supplier_id`, separando los artículos sin proveedor asignado en un bloque explícito.
- [x] Formatea mensajes limpios de WhatsApp legibles sin HTML ni dependencias de UI, con pruebas de salida exacta (*golden tests*).

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-core --locked whatsapp`
- [x] Build or broader check: `cargo clippy -p magatzem-core --all-targets`
- [x] Manual check: Inspeccionar un mensaje generado de muestra para validar legibilidad en móvil.

**Dependencies:** T04, T05

**Files likely touched:**
- `crates/magatzem-core/src/whatsapp.rs`
- `crates/magatzem-core/src/lib.rs`

**Estimated scope:** XS

---

## C03: Después de T07–T08
- [x] `cargo test -p magatzem-core --locked` pasa al 100% cubriendo todo el dominio puro de Fase 1
- [x] `magatzem-core` sigue libre de dependencias de GPUI, SQLite o red
- [x] Revisión del usuario completada

---

## T09: Configurar conexión SQLite WAL y migración v1 de tablas

**Status:** Done

**Description:** Implementar en `magatzem-storage` la apertura de base SQLite local (en archivo o `:memory:` para pruebas) aplicando `PRAGMA journal_mode = WAL`, `PRAGMA foreign_keys = ON`, `PRAGMA synchronous = NORMAL` y `PRAGMA busy_timeout = 5000`, junto con la migración idempotente `0001_init.sql` que crea las tablas `*_view`, `sync_state`, `sync_outbox`, `local_intents` y `media_cache_queue` según `docs/database-schema.md`.

**Acceptance criteria:**
- [x] Toda conexión abierta ejecuta y verifica `WAL`, `foreign_keys = ON`, `synchronous = NORMAL` y `busy_timeout = 5000`.
- [x] La migración `0001_init.sql` se aplica de forma idempotente mediante tabla de control de esquema y crea todas las tablas `*_view` y locales con sus `CHECK`s y claves foráneas (`local_intents.operation_id -> sync_outbox(operation_id) ON DELETE CASCADE`).
- [x] Pruebas unitarias verifican que las migraciones repetidas no fallan y que los `PRAGMA` quedan activos.

**Verification:**
- [x] Focused tests: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --locked migrations'`
- [x] Build or broader check: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo clippy --workspace --all-targets'`
- [x] Manual check: Inspeccionar `0001_init.sql` frente a `docs/database-schema.md` §4 para comprobar paridad de columnas y restricciones.

**Dependencies:** T02

**Files likely touched:**
- `crates/magatzem-storage/src/db.rs`
- `crates/magatzem-storage/src/migrations.rs`
- `crates/magatzem-storage/src/migrations/0001_init.sql`
- `crates/magatzem-storage/src/lib.rs`

**Estimated scope:** M

---

## T10: Implementar escrituras atómicas `BEGIN IMMEDIATE` para outbox, intenciones y medios

**Status:** Done

**Description:** Implementar en `magatzem-storage` el repositorio transaccional de escritura local usando `TransactionBehavior::Immediate` (`BEGIN IMMEDIATE`) para encolar operaciones `-1`/`+1` en `sync_outbox` + `local_intents` (sin tocar `*_view`), encadenar `depends_on_json` y registrar adjuntos offline en `media_cache_queue`, incluyendo validación local para impedir saldos plegados negativos.

**Acceptance criteria:**
- [x] Cada mutación local se ejecuta dentro de `TransactionBehavior::Immediate`, insertando atómicamente en `sync_outbox` y `local_intents` (con `operation_id` UUIDv7 y `active = 1`) sin modificar ninguna tabla `*_view`.
- [x] Un movimiento negativo (`qty_delta < 0`) que dejaría el saldo plegado `< 0` o sin permiso `inventory_use` se rechaza antes de confirmar la transacción, sin crear registros parciales.
- [x] `media_cache_queue` registra fotos offline (`local_pending`) y permite encolar una operación en `sync_outbox` con `depends_on_json` apuntando al `operation_id`/`media_id` previo.

**Verification:**
- [x] Focused tests: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --locked outbox'`
- [x] Build or broader check: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo clippy -p magatzem-storage --all-targets'`
- [x] Manual check: Verificar que si falla la inserción en `local_intents`, `sync_outbox` hace rollback completo.

**Dependencies:** T09

**Files likely touched:**
- `crates/magatzem-storage/src/error.rs`
- `crates/magatzem-storage/src/outbox.rs`
- `crates/magatzem-storage/src/media_queue.rs`
- `crates/magatzem-storage/src/lib.rs`

**Estimated scope:** M

---

## T11: Implementar proyector de vistas, lectura plegada y pruebas tras reinicio

**Status:** Done

**Description:** Implementar en `magatzem-storage` el proyector autorizado sobre `*_view`, las consultas del Tablero Diario que pliegan `stock_balances_view` + `local_intents` activos (`active = 1`), y el manejo de recibos de conflicto/rechazo (`conflict` / `rejected` -> `local_intents.active = 0` visible en «Por revisar»), acompañado de pruebas de integración con archivo SQLite real cerrado y reabierto.

**Acceptance criteria:**
- [x] Las consultas del tablero pliegan `*_view` + `local_intents` (`active = 1`) devolviendo existencias, semáforo y conteo de alertas sin alterar `*_view`.
- [x] Aplicar un recibo `applied` limpia `sync_outbox`/`local_intents` junto a la proyección actualizada; aplicar `conflict` (`INSUFFICIENT_STOCK` / `VERSION_CONFLICT`) o `rejected` pone `local_intents.active = 0` y expone el ítem en la consulta de **«Por revisar»**.
- [x] Las pruebas en archivo temporal SQLite cierran todas las conexiones tras registrar `-1`/`+1`, errores de `media_cache_queue` (`failed`) y conflictos, reabren la base desde disco y comprueban que el estado sobrevivió intacto.

**Verification:**
- [x] Focused tests: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --test persistence_tests --locked'`
- [x] Build or broader check: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked'`
- [x] Manual check: Verificar en `persistence_tests.rs` que las operaciones normales `pending` no generan alertas de error mientras los conflictos sí aparecen en «Por revisar».

**Dependencies:** T04, T10

**Files likely touched:**
- `crates/magatzem-storage/src/projector.rs`
- `crates/magatzem-storage/src/queries.rs`
- `crates/magatzem-storage/src/lib.rs`
- `crates/magatzem-storage/tests/persistence_tests.rs`

**Estimated scope:** M

---

## C04: Después de T09–T11
- [x] Pruebas de persistencia tras reinicio en disco (`WAL` + `BEGIN IMMEDIATE`) pasan
- [x] Manejo de conflictos (`INSUFFICIENT_STOCK`, `VERSION_CONFLICT`) y fallos de medio (`media_cache_queue`) verificado
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets` pasan
- [x] Revisión del usuario completada

---

## T12: Definir trait `HardwareBridge` y decodificador HID de escritorio

**Status:** Done

**Description:** Definir el trait público `HardwareBridge` en `magatzem-ui` (`ScanEvent`, `PhotoCaptureRequest`, `PrintLabelRequest`, `HardwareCapabilities`) para abstraer lectores HID, cámara móvil y NFC/RFID sin acoplar la UI a plataforma, e implementar en `magatzem-desktop` un adaptador de escritorio capaz de ensamblar ráfagas rápidas de teclado USB/Bluetooth HID terminadas en `Enter` sin interferir con la escritura humana normal.

**Acceptance criteria:**
- [x] `magatzem-ui/src/hardware.rs` define `HardwareBridge` y sus tipos asociados de forma agnóstica a escritorio y móvil.
- [x] `magatzem-desktop/src/hardware.rs` implementa `DesktopHardwareBridge` con acumulador HID por umbral de cadencia/sufijo `Enter` y reporte de capacidades (`hid_scanner = true`, `nfc = false`, `camera_scanner = false`).
- [x] Pruebas unitarias verifican la detección de una lectura HID completa frente a tecleo manual lento.

**Verification:**
- [x] Focused tests: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui -p magatzem-desktop --locked hardware'`
- [x] Build or broader check: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo clippy --workspace --all-targets'`
- [x] Manual check: Verificar que `magatzem-ui` no importa módulos de Windows, macOS, Android ni iOS.

**Dependencies:** T03

**Files likely touched:**
- `crates/magatzem-ui/src/hardware.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-desktop/src/hardware.rs`
- `crates/magatzem-desktop/src/lib.rs`

**Estimated scope:** S

---

## T13: Construir vista GPUI del Tablero de Estado Diario

**Status:** Done

**Description:** Construir en `magatzem-ui` la vista GPUI del **Tablero de Estado Diario** aplicando `laws-of-ux` y los invariantes visuales del sistema: banda superior de alertas clicables, búsqueda y filtros por ubicación/`item_kind`, filas con identidad + estado siempre con texto e ícono (nunca solo color), cifras con `tabular-nums` (`FontFeatures`), botones `-1`/`+1` ergonómicos (`>= 36px`), y acceso visible solo cuando existan elementos en **«Por revisar»**.

**Acceptance criteria:**
- [x] Cada fila del tablero muestra nombre/SKU, ubicación, semáforo con **texto + ícono**, cantidad y umbral con `FontFeatures` tabular (`tnum`), y botones `-1`/`+1` con objetivo mínimo clicable de `36px`.
- [x] Los filtros por texto, ubicación, `item_kind` y tarjetas de alerta (`Agotados`, `Bajo mínimo`, `Por vencer 30d`, `Por revisar` solo si `> 0`) actualizan el listado sin mostrar indicadores ruidosos de cola de sincronización normal.
- [x] Pruebas *headless* con `#[gpui::test]` (`TestAppContext` / `VisualTestContext`) verifican renderizado, filtros y emisión de acciones `-1`/`+1` sin errores.

**Verification:**
- [x] Focused tests: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui --locked'`
- [x] Build or broader check: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo clippy -p magatzem-ui --all-targets'`
- [x] Manual check: Inspeccionar `crates/magatzem-ui/src/dashboard.rs` confirmando citas a docs oficiales GPUI `0.3.0`, `tabular-nums` y regla no-color-alone.

**Dependencies:** T03, T04, T12

**Files likely touched:**
- `crates/magatzem-ui/src/theme.rs`
- `crates/magatzem-ui/src/dashboard.rs`
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-ui/tests/dashboard_tests.rs`

**Estimated scope:** M

---

## T14: Conectar acciones `-1`/`+1` offline sobre SQLite asíncrono en escritorio

**Status:** Done

**Description:** Integrar el Tablero de Estado Diario de `magatzem-ui` con `magatzem-storage` desde `magatzem-desktop` mediante un servicio de aplicación no bloqueante (`cx.background_spawn` + `cx.spawn` + `this.update` + `cx.notify()`), abriendo/migrando la base SQLite local (con soporte `MAGATZEM_DB_PATH` y semilla de demostración opcional cuando esté vacía), ejecutando `-1`/`+1` *offline* y verificando que los cambios persisten al reiniciar la aplicación.

**Acceptance criteria:**
- [x] Toda lectura y escritura en SQLite se ejecuta en `cx.background_spawn(...)` sin bloquear el hilo de renderizado de GPUI, actualizando la vista mediante `cx.notify()`.
- [x] Pulsar `-1` o `+1` persiste una operación `RecordMovement` (`qty_delta`) en `sync_outbox` + `local_intents` dentro de `BEGIN IMMEDIATE` y bloquea cualquier intento que deje saldo `< 0` mostrando mensaje claro sin corromper el estado.
- [x] Una prueba de flujo de escritorio verifica que los ajustes `-1`/`+1` realizados sobre un archivo SQLite persisten al recrear el servicio y recargar el tablero.

**Verification:**
- [x] Focused tests: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-desktop --locked'`
- [x] Build or broader check: `cmd /c 'call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [ ] Manual check: Ejecutar `cargo run -p magatzem-desktop --locked`, pulsar `-1` y `+1`, cerrar la ventana, volver a ejecutar y confirmar que los saldos actualizados se mantienen (flujo automatizado verificado en `desktop_flow_tests.rs` con `#[gpui::test]` y reapertura real en disco).

**Dependencies:** T11, T13

**Files likely touched:**
- `crates/magatzem-storage/src/queries.rs`
- `crates/magatzem-storage/src/lib.rs`
- `crates/magatzem-desktop/src/lib.rs`
- `crates/magatzem-desktop/src/main.rs`
- `crates/magatzem-desktop/src/app_service.rs`
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-ui/src/dashboard.rs`
- `crates/magatzem-desktop/tests/desktop_flow_tests.rs`

**Estimated scope:** M

---

## C05: Después de T12–T14
- [x] Toda la suite `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets` pasan
- [x] La ventana de escritorio `magatzem-desktop` ejecuta `-1`/`+1` offline sobre SQLite sin bloquear el hilo UI
- [x] Los cambios persisten tras cerrar y reabrir la aplicación
- [x] Revisión final del usuario y cierre de Fase 1
