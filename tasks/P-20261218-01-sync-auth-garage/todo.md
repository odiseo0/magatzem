# Task List: P-20261218-01-sync-auth-garage

**Plan:** [plan.md](plan.md)
**Updated:** 2026-12-18

## T01: Fijar dependencias HTTPS/keyring/crypto/channel y contratos DTO `api-v1` en `magatzem-sync`

**Status:** Done

**Description:** Fijar en `Cargo.toml` y `Cargo.lock` las versiones exactas de `ureq = "=3.6.0"` (`native-tls`, `gzip`, `json`), `keyring = "=3.6.3"` (por plataforma), `url = "=2.5.9"`, `sha2 = "=0.11.3"`, `hex = "=0.4.3"` y `smol = "=2.0.2"`, y definir en `crates/magatzem-sync/src/contracts.rs` los DTOs tipados `camelCase` de autenticación, contexto de workspace, snapshot/changes (cubriendo las 13 entidades de `docs/database-schema.md` y `requiresSnapshot`), operaciones, recibos, sobre uniforme de error `ApiErrorEnvelope` y medios presigned de `docs/api-v1.md` para desbloquear todas las capas HTTP, SSE y Garage sin tocar `magatzem-core`.

**Acceptance criteria:**
- [x] `Cargo.toml`, `Cargo.lock` y `crates/magatzem-sync/Cargo.toml` fijan versiones exactas sin introducir `aws-lc-rs`, Tokio adicional ni duplicar `gpui`/`rusqlite`, manteniendo `magatzem-core` 100% puro.
- [x] `crates/magatzem-sync/src/contracts.rs` serializa y deserializa fielmente `LoginRequest`/`AuthTokensResponse`, `WorkspaceCurrentDto`, `SyncSnapshotResponse`, `SyncChangesResponse`, `SyncOperationsRequest`/`Response`, `PresignUploadRequest`/`Response`, `PresignDownloadResponse` y `ApiErrorEnvelope` según `docs/api-v1.md`.
- [x] Pruebas unitarias en `magatzem-sync` validan `roundtrip` JSON `camelCase`, marcas UTC RFC 3339, fechas `YYYY-MM-DD`, importes decimales string y sobre uniforme de error.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Ejecutar `cargo tree -d` y `cargo tree -p magatzem-core` para confirmar ausencia de `aws-lc-rs` y pureza total de `magatzem-core`.

**Dependencies:** None

**Files likely touched:**
- `Cargo.toml`
- `Cargo.lock`
- `crates/magatzem-sync/Cargo.toml`
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/contracts.rs`

**Estimated scope:** M

---

## T02: Implementar soporte de contrato *vendored* `contracts/api-v1` y validador de conformidad

**Status:** Done

**Description:** Establecer la convención `contracts/api-v1/` en `magatzem` (documentando su origen exclusivo en `magatzem-api` y su estado inicial pendiente de exportación) e implementar en `crates/magatzem-sync/src/contract_check.rs` un validador automático capaz de leer los artefactos OpenAPI/JSON Schema *vendored* cuando existan y comprobar la paridad de rutas `/v1/*`, códigos `ApiErrorCode` y acciones de sincronización frente a los DTOs Rust de `magatzem-sync`.

**Acceptance criteria:**
- [x] `contracts/api-v1/README.md` documenta la frontera de propiedad (`magatzem-api` exporta, `magatzem` consume copia fijada) sin inventar ni duplicar artefactos autoritativos del backend.
- [x] `contract_check.rs` valida el catálogo mínimo de códigos `ApiErrorCode` (12 códigos), acciones offline/online-only y rutas `/v1/*` contra esquemas OpenAPI/JSON reales cuando estén presentes en `contracts/api-v1/`.
- [x] Un test dedicado en `magatzem-sync` verifica que la validación pasa sin artefactos exportados aún (modo fixture integrado) y detecta desviaciones cuando se le pasa un esquema con códigos o rutas faltantes.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync contract_check --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Confirmar que `contracts/api-v1/README.md` refleja fielmente `docs/README.md` y no modifica nada en `D:\Github\magatzem-api`.

**Dependencies:** T01

**Files likely touched:**
- `contracts/api-v1/README.md`
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/contract_check.rs`

**Estimated scope:** S

---

## T03: Añadir migración `0002_local_meta.sql`, proyección completa de las 13 tablas `*_view`, `apply_sync_changes` y swap atómico en `magatzem-storage`

**Status:** Done

**Description:** Extender `magatzem-storage` con la migración SQLite v2 (`0002_local_meta.sql` para `device_id` y `last_sse_event_id` no secretos), completar `SnapshotProjection` (con defaults retrocompatibles) y `apply_sync_changes` para cubrir las 13 tablas `*_view` de `0001_init.sql` (incluyendo campos monetarios opcionales en `items_view`, `item_uoms_view`, `rfid_tags_view`, `movements_view`, `restock_orders_view`, `restock_order_items_view`, `cycle_counts_view`), añadir guarda multi-workspace (`WorkspaceMismatch`) y proveer `apply_changes_and_clear_applied_ops` para proyectar cambios, limpiar operaciones `Applied` y avanzar `sync_state.last_cursor` en una sola transacción `BEGIN IMMEDIATE`.

**Acceptance criteria:**
- [x] La migración `0002_local_meta.sql` crea `local_meta` (exclusivamente para metadatos no secretos como `device_id` y `last_sse_event_id`) y las pruebas existentes de `schema_version` / migración idempotente se actualizan y pasan.
- [x] `apply_snapshot`, `apply_sync_changes` y `apply_changes_and_clear_applied_ops` cubren las 13 tablas `*_view` bajo `BEGIN IMMEDIATE`, rechazan mezclar otro `workspace_id` (`WorkspaceMismatch`) y nunca avanzan `sync_state.last_cursor` sin proyectar antes las filas afectadas.
- [x] Pruebas de persistencia tras cierre/reapertura en `magatzem-storage` verifican `upsert`/`delete` incremental en las 13 tablas `*_view`, swap atómico de cursor/outbox y preservación de `sync_outbox`/`local_intents` pendientes tras `apply_snapshot`.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Confirmar que `crates/magatzem-storage/Cargo.toml` no añade dependencias HTTP ni GPUI y que `local_meta` nunca almacena tokens o secretos.

**Dependencies:** None

**Files likely touched:**
- `crates/magatzem-storage/src/migrations/0002_local_meta.sql`
- `crates/magatzem-storage/src/migrations.rs`
- `crates/magatzem-storage/src/projector.rs`
- `crates/magatzem-storage/src/lib.rs`
- `crates/magatzem-storage/tests/persistence_tests.rs`

**Estimated scope:** M

---

## T04: Añadir primitivas de colas (`recover_in_flight_sync_queues`, `claim_ready_outbox_batch`, caché de medios y `failed_media`) en `magatzem-storage`

**Status:** Done

**Description:** Completar en `magatzem-storage` las operaciones `BEGIN IMMEDIATE` para el ciclo de colas offline: recuperación ante caídas (`recover_in_flight_sync_queues`: `sending` → `pending`, `uploading` → `local_pending`), despacho ordenado `claim_ready_outbox_batch` (omitiendo filas con dependencias sin resolver en `sync_outbox` o no-`confirmed` en `media_cache_queue`), liberación transitoria `release_sending_outbox_batch`, gestión de caché de medios (`record_cached_media_download`, `requeue_failed_media`, `purge_cached_only_media` preservando `local_pending`/`uploading`/`failed`) y listado de `failed_media` en `DashboardBundle`.

**Acceptance criteria:**
- [x] `claim_ready_outbox_batch` bloquea cualquier fila cuyo `depends_on_json` apunte a una operación pendiente/en conflicto en `sync_outbox` o a un medio no-`confirmed` en `media_cache_queue`, y `recover_in_flight_sync_queues` restaura filas interrumpidas en `sending`/`uploading`.
- [x] `purge_cached_only_media` limpia únicamente registros `cached_only` sin borrar jamás `local_pending`, `uploading` o `failed`; `requeue_failed_media` devuelve `failed` → `local_pending`.
- [x] `DashboardBundle` y consultas de `queries.rs` exponen `list_failed_media` además de `pending_review` manteniendo la regla de no mutar `*_view` desde acciones locales.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Verificar en `persistence_tests.rs` que una fila con `depends_on_json` nunca se reclama hasta que todas sus dependencias salen de `sync_outbox` y los medios referenciados están `confirmed`.

**Dependencies:** T03

**Files likely touched:**
- `crates/magatzem-storage/src/outbox.rs`
- `crates/magatzem-storage/src/media_queue.rs`
- `crates/magatzem-storage/src/queries.rs`
- `crates/magatzem-storage/tests/persistence_tests.rs`

**Estimated scope:** M

---

## C01: Después de T01–T04
- [x] `cargo tree -d` confirma única versión de `gpui` (`0.3.0`), `gpui_platform` (`0.3.0`), `rusqlite` (`0.44.0`) y ausencia de `aws-lc-rs`; `cargo tree -p magatzem-core` confirma pureza total
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Auditoría en dos ejes (`Standards` y `Spec` con `code-review`) realizada, hallazgos corregidos y reverificados
- [x] Revisión y aprobación del usuario completa

---

## T05: Implementar `SessionStore` nativo (`keyring`) y `AuthManager` JWT con refresh rotatorio *single-flight*

**Status:** Done

**Description:** Implementar en `magatzem-sync` el almacenamiento seguro de credenciales de sesión (`SessionStore` con `KeyringSessionStore` sobre `keyring = "=3.6.3"` y `InMemorySessionStore` para pruebas), los errores tipados en `error.rs`, y `AuthManager` para gestionar inicio de sesión, lectura de token vigente, cierre de sesión y rotación *single-flight* de `refreshToken` cuando expire el JWT o llegue un `401 Unauthorized`, evitando exponer secretos en SQLite o logs.

**Acceptance criteria:**
- [x] `StoredSession` / `AuthTokens` redactan `access_token` y `refresh_token` en `Debug`, y jamás se persisten en SQLite ni archivos de texto plano.
- [x] `AuthManager` serializa solicitudes concurrentes de refresh (*single-flight*) para que dos hilos simultáneos no invaliden un `refreshToken` rotatorio en `magatzem-api`, y limpia la sesión ante `401` definitivo en `/v1/auth/refresh`.
- [x] Pruebas unitarias con `InMemorySessionStore` cubren almacenamiento, carga, limpieza y refresh *single-flight* sin duplicar llamadas de red.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync auth --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Inspeccionar la implementación `Debug` de `StoredSession`/`AuthTokens` y confirmar en `magatzem-storage` que no existen tablas ni columnas de tokens.

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/error.rs`
- `crates/magatzem-sync/src/session_store.rs`
- `crates/magatzem-sync/src/auth.rs`

**Estimated scope:** M

---

## T06: Implementar `ApiHttpClient` (`ureq 3.6.0` + `native-tls`) para auth, bootstrap de workspace y sync

**Status:** Done

**Description:** Implementar en `crates/magatzem-sync/src/http_client.rs` el cliente HTTPS `/v1` sobre `ureq = "=3.6.0"` configurado explícitamente con `TlsProvider::NativeTls` y `http_status_as_error(false)`, cubriendo `POST /v1/auth/login`, `POST /v1/auth/refresh`, `GET /v1/workspaces/current` (permitiendo bootstrap inicial cuando `X-Workspace-Id` aún no está fijado), `GET /v1/sync/snapshot`, `GET /v1/sync/changes`, `POST /v1/sync/operations`, validación de esquema `https://` (salvo loopback), encabezados estándar (`Authorization`, `X-Workspace-Id`, `X-Device-Id`) y reintento único tras refresh automático ante `401`.

**Acceptance criteria:**
- [x] `ApiHttpClient` valida URL base (`https://` o loopback `http://127.0.0.1` / `http://localhost`), inyecta `Authorization`, `X-Workspace-Id` (obligatorio en `/v1/sync/*`) y `X-Device-Id`, y mapea `4xx`/`5xx` desde `ApiErrorEnvelope` (incluyendo `410 Gone` de cursor expirado) hacia `SyncError`.
- [x] Ante `401 UNAUTHORIZED` en rutas protegidas, `ApiHttpClient` dispara un único refresh rotatorio vía `AuthManager` y reintenta la petición exactamente una vez antes de escalar sesión expirada.
- [x] Pruebas de integración contra un servidor HTTP TCP local en proceso validan `login`, `refresh`, `workspaces/current` (con y sin `X-Workspace-Id`), `sync/snapshot`, `sync/changes` y `sync/operations` con errores `401`/`403`/`409`/`410`.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync http_client --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Verificar en `http_client.rs` la configuración explícita de `TlsProvider::NativeTls` y `http_status_as_error(false)` con enlace oficial de `docs.rs/ureq/3.6.0`.

**Dependencies:** T05

**Files likely touched:**
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/error.rs`
- `crates/magatzem-sync/src/http_client.rs`
- `crates/magatzem-sync/tests/http_sse_integration.rs`

**Estimated scope:** M

---

## T07: Implementar `SseClient` para `GET /v1/sync/stream` con parser WHATWG, `Last-Event-ID`, backoff interrumpible y degradación elegante

**Status:** Done

**Description:** Implementar en `crates/magatzem-sync/src/sse.rs` el cliente de eventos SSE sobre `GET /v1/sync/stream` usando `Body::into_reader()` + `BufReader` de `ureq 3.6.0`, implementando un parser conforme a WHATWG (`event:`, `data:`, `id:`, `retry:`, comentarios `:`), envío y persistencia de `Last-Event-ID`, cálculo de backoff exponencial interrumpible mediante `Condvar::wait_timeout` (nunca `thread::sleep` sin cancelación), renovación de token ante `401`, degradación elegante a polling de respaldo ante `404`/`405` y señal de *catch-up* tras reconexión.

**Acceptance criteria:**
- [x] El parser SSE maneja eventos multilínea, comentarios de *keep-alive*, campo `retry:` del servidor y actualización de `Last-Event-ID`, sin transportar ni depender de payloads sensibles en el stream (`docs/api-v1.md` §2.9).
- [x] El bucle de reconexión usa un `ureq::Agent` con presupuesto acotado (`timeout_recv_body`), aplica backoff exponencial interrumpible vía `Condvar`, reintenta refresh JWT ante `401`, degrada limpiamente ante `404`/`405`, y finaliza de inmediato al activar la señal `AtomicBool` de parada.
- [x] Pruebas unitarias del parser/backoff y pruebas de integración contra un servidor SSE mock TCP en proceso verifican cortes de red, reenvío de `Last-Event-ID`, disparo de *catch-up* al reconectar y parada limpia en milisegundos.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync sse --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Confirmar que `SseClient` documenta la semántica de `timeout_recv_body` de `ureq 3.6.0` y no bloquea el cierre de hilos con `thread::sleep`.

**Dependencies:** T06

**Files likely touched:**
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/sse.rs`
- `crates/magatzem-sync/tests/http_sse_integration.rs`

**Estimated scope:** M

---

## C02: Después de T05–T07
- [x] Pruebas de integración contra mock HTTP/SSE local cubren login, refresh *single-flight*, `/v1/workspaces/current`, snapshot, changes, operations, SSE `Last-Event-ID`, backoff interrumpible y parada cooperativa
- [x] Tokens redactados en `Debug`, ausentes de SQLite y rechazadas URLs no-HTTPS fuera de loopback
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan
- [x] Auditoría en dos ejes (`Standards` y `Spec` con `code-review`) realizada, hallazgos corregidos y reverificados
- [x] Revisión y aprobación del usuario completa

---

## T08: Implementar `GarageMediaClient` para `presign-upload`, `PUT` directo aislado, `confirm` y `presign-download` con caché atómica

**Status:** Done

**Description:** Implementar en `crates/magatzem-sync/src/media_client.rs` las llamadas de API `/v1/media/presign-upload`, `/v1/media/{mediaId}/confirm` (con `Idempotency-Key`) y `/v1/media/{mediaId}/presign-download`, junto con un `ureq::Agent` aislado para transferencia directa a Garage S3 (`PUT` con archivo en streaming y `GET` hacia archivo temporal + rename atómico dentro de `media_cache/` usando `<media_id>.<ext>` sanitizado y verificación de tamaño + SHA-256 mediante `sha2` + `hex`), garantizando aislamiento absoluto de credenciales de API frente a Garage.

**Acceptance criteria:**
- [x] El `ureq::Agent` usado para `uploadUrl`/`downloadUrl` de Garage S3 jamás envía `Authorization`, `X-Workspace-Id` ni `X-Device-Id`, aplicando únicamente `requiredHeaders` devueltos por `/v1/media/presign-upload`.
- [x] La subida valida SHA-256 y tamaño del archivo local antes de solicitar presign/PUT, y la descarga escribe de forma atómica (temporal + rename) bajo nombre `<media_id>.<ext>` sanitizado sin *path traversal*.
- [x] Pruebas contra servidores mock separados (API + Garage S3) verifican el flujo de 3 pasos (`presign-upload` → `PUT` → `confirm`), `presign-download` atómico y ausencia total de cabeceras de API en Garage.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync media_client --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Confirmar que `magatzem-sync` no contiene referencias a credenciales S3 (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, SDK S3) ni cabeceras API hacia Garage.

**Dependencies:** T06

**Files likely touched:**
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/http_client.rs`
- `crates/magatzem-sync/src/media_client.rs`
- `crates/magatzem-sync/tests/media_pipeline_integration.rs`

**Estimated scope:** M

---

## T09: Implementar `MediaQueueWorker` sobre `media_cache_queue` y desbloqueo verificado de `depends_on_json`

**Status:** Done

**Description:** Implementar en `crates/magatzem-sync/src/media_worker.rs` el procesador de `media_cache_queue` que reclama entradas `local_pending` en `BEGIN IMMEDIATE`, pasa a `uploading`, ejecuta la subida + confirmación fuera de `Mutex<Storage>`, marca `confirmed` (desbloqueando en `sync_outbox` las operaciones que referencian ese `media_id` en `depends_on_json`) o clasifica errores transitorios vs. permanentes marcando `failed` con `last_error` legible si falla el archivo local, SHA-256, Garage o `/confirm`, además de cachear descargas `presign-download` con `record_cached_media_download`.

**Acceptance criteria:**
- [x] Ninguna llamada de red ni lectura pesada de archivo ocurre manteniendo tomado `Mutex<Storage>`; cada transición en `media_cache_queue` ocurre en una transacción SQLite breve.
- [x] Cuando un `media_id` pasa a `confirmed`, `claim_ready_outbox_batch` desbloquea automáticamente las operaciones dependientes (p. ej. `CreateItem` o `CreateIncident` con `photoMediaId`).
- [x] Cuando falla el `PUT` a Garage, `confirm`, falta el archivo local o no coincide el SHA-256, el registro pasa a `failed` con `last_error` explícito y las operaciones dependientes permanecen bloqueadas sin enviarse prematuramente.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync media_worker --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Inspeccionar la prueba donde `CreateIncident` en `sync_outbox` espera en `pending` hasta que su foto en `media_cache_queue` llega a `confirmed`.

**Dependencies:** T04, T08

**Files likely touched:**
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/media_worker.rs`
- `crates/magatzem-sync/tests/media_pipeline_integration.rs`

**Estimated scope:** M

---

## C03: Después de T08–T09
- [x] Pruebas de integración verifican el flujo completo de 3 pasos en Garage, descarga cacheada atómica bajo `media_cache/`, purga segura (`cached_only`) y desbloqueo de `depends_on_json`
- [x] El `PUT`/`GET` a Garage nunca envía `Authorization`, `X-Workspace-Id` ni `X-Device-Id`
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan
- [x] Auditoría en dos ejes (`Standards` y `Spec` con `code-review`) realizada, hallazgos corregidos y reverificados
- [x] Revisión y aprobación del usuario completa

---

## T10: Implementar `mapper.rs` y `SyncEngine` para ciclo atómico snapshot, changes, medios y push de outbox

**Status:** Done

**Description:** Implementar en `crates/magatzem-sync/src/mapper.rs` y `crates/magatzem-sync/src/engine.rs` la conversión de DTOs de `api-v1` hacia proyecciones de `magatzem-storage` (incluyendo las 13 tablas `*_view` y mapeo de movimientos) y el ciclo completo `SyncEngine::sync_once`: recuperación inicial `recover_in_flight_sync_queues`, verificación de contexto/permisos vía `GET /v1/workspaces/current`, bootstrap por `GET /v1/sync/snapshot` si no hay cursor o si el servidor responde `410 Gone`/`requiresSnapshot`, drenaje de medios pendientes, push por rondas acotadas de `claim_ready_outbox_batch` → `POST /v1/sync/operations`, y swap atómico `GET /v1/sync/changes?cursor=C_prev` → `apply_changes_and_clear_applied_ops` para que `last_cursor` nunca avance sin proyectar los cambios del servidor.

**Acceptance criteria:**
- [x] Ante recibos `Applied`, `SyncEngine` mantiene `C_prev`, descarga `/v1/sync/changes?cursor=C_prev` y ejecuta `apply_changes_and_clear_applied_ops` en una única transacción `BEGIN IMMEDIATE` (evitando parpadeo de saldos obsoletos); recibos `Conflict`/`Rejected` apagan `local_intents.active = 0` preservando «Por revisar».
- [x] Ante errores de red o HTTP `5xx` transitorios en `/v1/sync/operations`, `SyncEngine` devuelve el lote a `pending` (`release_sending_outbox_batch`); ante `410 Gone`/`requiresSnapshot` re-descarga `snapshot` conservando `sync_outbox`; ante revocación `inventory_read` (`403`) pausa la sincronización sin bucles.
- [x] Pruebas de integración contra servidor mock local verifican ciclo E2E completo (snapshot inicial, `-1/+1` offline, medio + outbox encadenado, swap atómico de cursor, `410` resync y `403` revocación).

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync engine --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Confirmar que `SyncEngine` jamás mantiene `Mutex<Storage>` tomado durante llamadas a `ApiHttpClient` o `GarageMediaClient`.

**Dependencies:** T04, T07, T09

**Files likely touched:**
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/mapper.rs`
- `crates/magatzem-sync/src/engine.rs`
- `crates/magatzem-sync/tests/sync_engine_integration.rs`

**Estimated scope:** M

---

## T11: Implementar conciliación real de conflictos (`ResolveEscalatedSyncConflict`, nuevo `operationId`, protección de dependientes y medios fallidos)

**Status:** Done

**Description:** Implementar en `magatzem-storage` (bajo `BEGIN IMMEDIATE`) y `crates/magatzem-sync/src/reconcile.rs` el flujo real de conciliación de la bandeja **«Por revisar»**: lectura fresca obligatoria del servidor (`GET /v1/workspaces/current` + `GET /v1/sync/changes` o snapshot), verificación de permiso `inventory_manage` para `ResolveEscalatedSyncConflict` (*online-only*), emisión de un nuevo `operationId` UUIDv7 al reintentar (nunca reutilizando el `operationId` rechazado en `sync_operation_receipts`), protección frente a hijos huérfanos en `depends_on_json` al descartar conflictos padre, y reencolado de medios `failed`.

**Acceptance criteria:**
- [x] Reintentar un conflicto nunca reutiliza el `operationId` previo: refresca primero el estado del servidor, valida permiso `inventory_manage` en resolución escalada (`ResolveEscalatedSyncConflict`) y emite un nuevo `operationId` UUIDv7 en `sync_outbox` + `local_intents`.
- [x] Descartar una entrada en «Por revisar» verifica dependientes en `depends_on_json` (bloqueando o descartando en cascada atómica según el contrato en `BEGIN IMMEDIATE`), limpia `local_intents` y preserva íntegras las tablas `*_view` aceptadas.
- [x] Pruebas cubren conciliación de `INSUFFICIENT_STOCK` (reintento tras reposición remota + descarte), `VERSION_CONFLICT`, `FORBIDDEN_PERMISSION`, protección de hijos con `depends_on_json` y reencolado de `media_cache_queue` `failed`.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-storage -p magatzem-sync reconcile --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Confirmar que el adaptador de `ResolveEscalatedSyncConflict` en `contracts.rs`/`reconcile.rs` está aislado para alinearse con `contracts/api-v1/` cuando `magatzem-api` lo exporte.

**Dependencies:** T10

**Files likely touched:**
- `crates/magatzem-storage/src/outbox.rs`
- `crates/magatzem-sync/src/contracts.rs`
- `crates/magatzem-sync/src/http_client.rs`
- `crates/magatzem-sync/src/reconcile.rs`
- `crates/magatzem-sync/tests/sync_engine_integration.rs`

**Estimated scope:** M

---

## C04: Después de T10–T11
- [x] Pruebas E2E con servidor mock verifican ciclo completo de sync silenciosa, swap atómico de cursor, fallback `410`/`403` y conciliación real de `INSUFFICIENT_STOCK`, `VERSION_CONFLICT`, `depends_on_json` y medios fallidos
- [x] Recuperación ante caídas tras cierre abrupto con `sending`/`uploading` verificada en disco SQLite
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan
- [x] Auditoría en dos ejes (`Standards` y `Spec` con `code-review`) realizada, hallazgos corregidos y reverificados
- [x] Revisión y aprobación del usuario completa

---

## T12: Integrar `SyncWorker`, escucha SSE/polling y bootstrap remoto (`workspace_id: Option<Uuid>`) en `magatzem-desktop`

**Status:** Done

**Description:** Implementar `crates/magatzem-desktop/src/sync_worker.rs` y adaptar `DesktopAppService` para soportar `workspace_id: Option<Uuid>` y configuración opcional (`MAGATZEM_API_URL`, `MAGATZEM_MEDIA_CACHE_DIR`): sin `MAGATZEM_API_URL`, la app conserva el arranque 100% *offline* de Fase 1; con `MAGATZEM_API_URL` sobre una base vacía, no inserta semilla demo ni falla al abrir, sino que espera login remoto, resuelve `workspace_id` vía `GET /v1/workspaces/current`, descarga el snapshot y mantiene un `SyncWorker` en segundo plano (SSE + fallback polling) comunicando eventos (`DashboardRefreshed`, `AuthRequired`, `SyncIssue`) por `smol::channel`.

**Acceptance criteria:**
- [x] Sin `MAGATZEM_API_URL`, `magatzem-desktop` conserva intacto el arranque *offline* de Fase 1; con `MAGATZEM_API_URL` y BD vacía, abre sin semilla demo ni error fatal y emite `AuthRequired` hasta completar bootstrap remoto.
- [x] `SyncWorker` ejecuta `SyncEngine` + `SseClient` fuera del hilo UI de GPUI, reacciona a eventos SSE o a mutaciones locales (`-1/+1`), persiste `device_id` en `local_meta` y emite actualizaciones por `smol::channel` de forma silenciosa en tráfico normal.
- [x] Pruebas en `magatzem-desktop` validan arranque remoto en BD vacía, disparo de sync tras `-1/+1`, aviso `AuthRequired` ante `401` y cierre ordenado de hilos al soltar el worker.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-desktop sync_worker --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Confirmar que `SyncWorker` nunca ejecuta llamadas HTTP ni `Storage` en el hilo principal de GPUI.

**Dependencies:** T11

**Files likely touched:**
- `crates/magatzem-desktop/Cargo.toml`
- `crates/magatzem-desktop/src/lib.rs`
- `crates/magatzem-desktop/src/app_service.rs`
- `crates/magatzem-desktop/src/sync_worker.rs`

**Estimated scope:** M

---

## T13: Construir panel accionable «Por revisar» (conflictos + medios fallidos) y panel de sesión con `FocusTarget` en `magatzem-ui`

**Status:** Done

**Description:** Implementar `crates/magatzem-ui/src/review_panel.rs` y extender `DailyDashboardView` (`DashboardData`, `FailedMediaViewModel`, callbacks de conciliación/reintento de medio/login y enrutado explícito de foco `FocusTarget`: `Search | LoginEmail | LoginPassword`) para mostrar la bandeja accionable **«Por revisar»** (conflictos/rechazos reales + medios fallidos con `↻ Reintentar` / `Descartar` >= `36px`, texto + ícono y `tabular-nums`) y un panel compacto de inicio/renovación de sesión visible solo cuando hay servidor configurado y la sesión lo requiere, respetando `laws-of-ux` y sin filtrar tecleos de contraseña hacia la búsqueda o lector HID.

**Acceptance criteria:**
- [x] La tarjeta y bandeja «Por revisar» permanecen ocultas cuando `pending_review + failed_media == 0`; al existir entradas (conflictos o medios fallidos), cada fila muestra ícono + etiqueta textual del error, contexto y botones `↻ Reintentar` / `Descartar` (`>= 36px`).
- [x] El panel de sesión aparece solo cuando `auth_prompt_visible = true`, usa `FocusTarget` (`LoginEmail`/`LoginPassword`) para enmascarar la contraseña (`••••••`) y aislar `handle_key_down` de `search_query` y del decodificador HID (`Tab`, `Enter`, `Escape`).
- [x] Pruebas *headless* `#[gpui::test]` en `magatzem-ui` validan visibilidad condicional de «Por revisar» (incluyendo medios fallidos), aislamiento de foco/teclado en el panel de login y emisión de callbacks `Reintentar`/`Descartar`/login.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Verificar que `crates/magatzem-ui/Cargo.toml` sigue sin depender de `gpui_platform`, `rusqlite` ni `ureq`.

**Dependencies:** None

**Files likely touched:**
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-ui/src/review_panel.rs`
- `crates/magatzem-ui/src/dashboard.rs`
- `crates/magatzem-ui/tests/dashboard_tests.rs`

**Estimated scope:** M

---

## T14: Conectar `SyncWorker`, conciliación «Por revisar» y autenticación en `DesktopRootView` con pruebas *headless* `#[gpui::test]` E2E

**Status:** Done

**Description:** Cablear `SyncWorker` y los eventos de `smol::channel` dentro de `DesktopRootView` (`crates/magatzem-desktop/src/shell.rs` y `main.rs`) mediante `cx.spawn` + `this.update` + `cx.notify()`, conectando los handlers de «Por revisar» (`Reintentar` / `Descartar` / reintentar medio fallido) y login remoto sobre BD vacía o existente para cerrar el flujo E2E sin bloquear el hilo UI de GPUI, validado por pruebas *headless* `#[gpui::test]` contra un servidor mock local en `desktop_sync_tests.rs`.

**Acceptance criteria:**
- [x] `DesktopRootView` escucha `SyncEvent` desde `smol::channel` en un `Task` de `cx.spawn` y actualiza `DailyDashboardView` en segundo plano sin bloquear `-1/+1` ni el lector HID.
- [x] Pulsar `Reintentar`, `Descartar`, `Reintentar subida` o enviar credenciales desde la UI ejecuta la operación en `cx.background_spawn` / `SyncWorker` y actualiza la vista al completar.
- [x] Pruebas *headless* `#[gpui::test]` verifican E2E: BD vacía + login contra mock → bootstrap de `workspace_id` + snapshot → `-1` optimista → conflicto `INSUFFICIENT_STOCK` en «Por revisar» → conciliación exitosa (`Reintentar` / `Descartar` / `Reintentar subida` con Garage) y desaparición de la bandeja.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-desktop --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [ ] Manual check: Ejecutar `cargo run -p magatzem-desktop --locked` bajo entorno MSVC (modo *offline* sin `MAGATZEM_API_URL` y modo conectado contra servidor local) para validar fluidez y cierre limpio de ventana.

**Dependencies:** T12, T13

**Files likely touched:**
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-desktop/src/main.rs`
- `crates/magatzem-desktop/tests/desktop_flow_tests.rs`
- `crates/magatzem-desktop/tests/desktop_sync_tests.rs`

**Estimated scope:** M

---

## C05: Después de T12–T14 (Cierre de Fase 2 — Opción A)
- [x] Toda la suite `cargo test --workspace --locked` (incluyendo `#[gpui::test]` e integración E2E mock) pasa sin fallos (`102/102` pruebas)
- [x] `cargo clippy --workspace --all-targets -- -D warnings` pasa con 0 advertencias
- [x] Escritorio arranca 100% *offline* sin `MAGATZEM_API_URL`, soporta bootstrap remoto sobre BD vacía con `MAGATZEM_API_URL`, sincroniza silenciosamente y concilia conflictos/medios reales en «Por revisar» sin bloquear el hilo UI
- [x] Auditoría final en dos ejes (`Standards` y `Spec` con `code-review`) realizada, hallazgos corregidos y reverificados
- [x] Revisión final y aprobación del usuario para cerrar Fase 2 (Opción A)
