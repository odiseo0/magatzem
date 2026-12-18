# P-20261218-01-sync-auth-garage: Fase 2 (Opción A) — Motor de Sync HTTPS, Autenticación JWT y Garage S3

**Status:** Completed
**Created:** 2026-12-18
**Updated:** 2026-12-18
**Task list:** [todo.md](todo.md)
**Plan previo relacionado:** [P-20261217-01-client-foundation](../P-20261217-01-client-foundation/plan.md) (`Completed`)

## Overview

Implementar el motor de sincronización HTTPS, autenticación JWT con almacenamiento seguro de tokens, transferencia multimedia por URLs prefirmadas de Garage S3 y conciliación real de la bandeja **«Por revisar»** para el cliente `magatzem` en `D:\Github\magatzem`, partiendo de la línea base de Fase 1 (`58/58` pruebas, `0` advertencias en `clippy -D warnings`) y manteniendo aislamiento estricto frente a `magatzem-api` (sin monorepo).

El resultado observable de esta Fase 2 (Opción A) es:
1. Cliente HTTPS `/v1` en `magatzem-sync` con login/refresh JWT rotatorio (*single-flight*), almacenamiento seguro de tokens en el llavero nativo del sistema operativo (`keyring`), bootstrap de contexto (`GET /v1/workspaces/current`), descarga inicial (`GET /v1/sync/snapshot`), deltas incrementales (`GET /v1/sync/changes`), envío en lote (`POST /v1/sync/operations`) y canal SSE (`GET /v1/sync/stream`) con reconexión, `Last-Event-ID`, backoff interrumpible y degradación elegante a polling si SSE no está habilitado.
2. Motor y worker de sincronización silenciosa en segundo plano (`SyncEngine` + `SyncWorker`) conectado a `magatzem-storage` (`sync_outbox`, `local_intents`, `sync_state`, `local_meta` y las 13 tablas `*_view`) y a `magatzem-desktop` sin bloquear nunca el hilo UI de GPUI, soportando tanto arranque 100% *offline* (sin `MAGATZEM_API_URL`) como bootstrap remoto sobre base vacía (`workspace_id: Option<Uuid>`).
3. Pipeline de medios `media_cache_queue` contra `POST /v1/media/presign-upload`, `PUT` directo a Garage S3 por URL prefirmada (sin reenviar `Authorization`, `X-Workspace-Id` ni almacenar claves S3), confirmación `POST /v1/media/{mediaId}/confirm`, descarga cacheada atómica `GET /v1/media/{mediaId}/presign-download` bajo `media_cache/` con verificación SHA-256, limpieza segura de `cached_only` y desbloqueo automático de `depends_on_json`.
4. Flujo real de conciliación de la bandeja **«Por revisar»** (`conflict`/`rejected`, `ResolveEscalatedSyncConflict`, lectura fresca previa, reintento seguro con nuevo `operationId` UUIDv7, protección de dependientes en `depends_on_json` al descartar y reencolado de medios fallidos) más soporte de conformidad para contratos *vendored* `contracts/api-v1/` cuando `magatzem-api` los exporte.

### Alcance incluido vs. excluido

- **Incluido en Fase 2 (Opción A):** crates `magatzem-sync`, `magatzem-storage`, `magatzem-ui`, `magatzem-desktop`, migración SQLite `0002_local_meta.sql` y carpeta `contracts/api-v1/` en `D:\Github\magatzem`, verificados mediante pruebas unitarias, pruebas de contrato, pruebas de persistencia tras reinicio, pruebas de integración contra servidores mock TCP/HTTP/SSE/Garage locales en proceso y pruebas *headless* `#[gpui::test]`.
- **Excluido de Fase 2 (Opción A):**
  - Cualquier edición o cambio en el repositorio hermano `magatzem-api`.
  - Conexiones directas del cliente a PostgreSQL o almacenamiento de credenciales S3 de Garage.
  - Crate móvil `magatzem-mobile` (`gpui-mobile`, Android/iOS).
  - Pantallas completas de Conteo Rápido, Recepción a Ciegas, 4 KPIs semanales e ingesta RFID externa.
  - Pruebas contra despliegues remotos reales de `magatzem-api` o un clúster Garage S3 en producción.

## Source of Truth

### Especificación del repositorio `magatzem`
- Guía de arquitectura e invariantes: [AGENTS.md](../../AGENTS.md)
- Reglas de planificación y checklist de planes: [tasks/README.md](../README.md)
- Línea base cerrada de Fase 1: [P-20261217-01-client-foundation/plan.md](../P-20261217-01-client-foundation/plan.md)
- Índice de documentación y gobernanza de contratos: [docs/README.md](../../docs/README.md)
- Investigación funcional y reglas de almacén: [docs/investigacion-inicial.md](../../docs/investigacion-inicial.md)
- Arquitectura de dos repositorios, Garage S3 y sincronización: [docs/architecture.md](../../docs/architecture.md)
- Esquema físico PostgreSQL + SQLite local: [docs/database-schema.md](../../docs/database-schema.md)
- Contrato REST v1, errores, Garage, SSE y sync: [docs/api-v1.md](../../docs/api-v1.md)

### Toolchain y dependencias oficiales verificadas (`docs-first-framework-code`)
- **Comando verificado de compilación, pruebas y lint bajo MSVC BuildTools (`CARGO_HOME=D:\.cargo` en PowerShell 5.1):**
  `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- **Dependencias existentes fijadas en `Cargo.toml` / `Cargo.lock` (preservadas sin cambios de versión):**
  - `gpui = "=0.3.0"` — https://docs.rs/gpui/0.3.0 | https://gpui.rs/docs/concepts/async/ | https://docs.rs/gpui/0.3.0/gpui/struct.BackgroundExecutor.html
  - `gpui_platform = "=0.3.0"` — https://docs.rs/gpui_platform/0.3.0
  - `rusqlite = "=0.44.0"` (`features = ["bundled"]`, `TransactionBehavior::Immediate`) — https://docs.rs/rusqlite/0.44.0/rusqlite/enum.TransactionBehavior.html
  - `uuid = "=1.29.3"`, `chrono = "=0.4.46"`, `serde = "=1.0.230"`, `serde_json = "=1.0.157"`, `thiserror = "=2.0.21"`
- **Nuevas dependencias o dependencias promovidas al workspace (versiones exactas verificadas en `crates.io` / `Cargo.lock` y `docs.rs`):**
  - `ureq = { version = "=3.6.0", default-features = false, features = ["native-tls", "gzip", "json"] }` — https://docs.rs/ureq/3.6.0/ureq/ | https://docs.rs/ureq/3.6.0/ureq/tls/enum.TlsProvider.html#variant.NativeTls | https://docs.rs/ureq/3.6.0/ureq/config/struct.ConfigBuilder.html#method.http_status_as_error | https://docs.rs/ureq/3.6.0/ureq/config/struct.ConfigBuilder.html#method.timeout_recv_body | https://docs.rs/ureq/3.6.0/ureq/struct.Body.html#method.into_reader
  - `keyring = "=3.6.3"` (`default-features = false`, activando por plataforma: `windows-native` en Windows, `apple-native` en macOS, `sync-secret-service` + `crypto-rust` en Linux) — https://docs.rs/keyring/3.6.3/keyring/struct.Entry.html | https://docs.rs/keyring/3.6.3/keyring/enum.Error.html
  - `url = "=2.5.9"` (ya resuelta en `Cargo.lock`) — https://docs.rs/url/2.5.9/url/struct.Url.html
  - `sha2 = "=0.11.3"` (ya resuelta en `Cargo.lock`) — https://docs.rs/sha2/0.11.3/sha2/
  - `hex = "=0.4.3"` (ya resuelta en `Cargo.lock`) — https://docs.rs/hex/0.4.3/hex/
  - `smol = "=2.0.2"` (ya resuelta en `Cargo.lock`, usada para `smol::channel` entre `SyncWorker` y `DesktopRootView`) — https://docs.rs/smol/2.0.2/smol/channel/index.html

## Architecture Decisions

### 1. DAG Limpio de Crates e Interfaces Públicas
El grafo de dependencias del workspace permanece estrictamente acíclico:
```text
magatzem-core  <──  magatzem-storage  <──  magatzem-sync  <──  magatzem-desktop
     ^                                                                 ^
     └───────────────────────  magatzem-ui  ───────────────────────────┘
```

| Crate | Responsabilidad en Fase 2 | Dependencias prohibidas |
|---|---|---|
| `magatzem-core` | Permanece 100% puro sin cambios de red/I/O; conserva reglas de dominio y tipos base | GPUI, SQLite, HTTP, `getrandom`, `chrono/clock`, `windows-link` |
| `magatzem-storage` | Añade migración `0002_local_meta.sql` (`device_id`, `last_sse_event_id`), proyección completa de las 13 tablas `*_view` (incluyendo importes monetarios opcionales en `items_view`), `apply_sync_changes`, `apply_changes_and_clear_applied_ops`, guarda `WorkspaceMismatch`, recuperación tras caídas (`recover_in_flight_sync_queues`), despacho `claim_ready_outbox_batch` respetando `depends_on_json`, `release_sending_outbox_batch`, higiene/reencolado de caché multimedia y conciliación segura en `BEGIN IMMEDIATE` | GPUI, clientes HTTP |
| `magatzem-sync` | Contratos wire `api-v1` (`contracts.rs`), verificador `contracts/api-v1/` (`contract_check.rs`), `SessionStore` (`KeyringSessionStore` + `InMemorySessionStore`), `AuthManager` (JWT + refresh *single-flight*), `ApiHttpClient` (`ureq` + `native-tls`), `SseClient` (`/v1/sync/stream`), `GarageMediaClient` + `MediaQueueWorker`, `mapper.rs`, `SyncEngine` y `ConflictReconciler` | GPUI, PostgreSQL directo, claves S3 |
| `magatzem-ui` | Añade `review_panel.rs` (bandeja accionable «Por revisar» para conflictos/rechazos y medios fallidos + panel mínimo de inicio/renovación de sesión con enrutado explícito de foco `FocusTarget`) cumpliendo `laws-of-ux` y sincronización silenciosa | HTTP, SQLite, `gpui_platform`, FFI nativo |
| `magatzem-desktop` | Integra `SyncWorker` (SSE + polling de respaldo + `smol::channel`), soporta bootstrap remoto sobre base SQLite vacía (`workspace_id: Option<Uuid>`) y conecta `DesktopRootView` (`cx.spawn` + `this.update` + `cx.notify()`) operando 100% *offline* si `MAGATZEM_API_URL` no está definido | Lógica de negocio duplicada o SQL crudo fuera de `magatzem-storage` |

### 2. Elección Técnica de Transporte HTTP/TLS (`ureq 3.6.0` + `native-tls`) y SSE Cooperativo
- El entorno Windows MSVC verificado no dispone de `cmake` ni `nasm`, por lo que las rutas por defecto basadas en `aws-lc-rs` (`ureq` `rustls` o `reqwest` `rustls`) fallarían en compilación nativa. Con `ureq = "=3.6.0"` y `native-tls` se utiliza SChannel en Windows (Secure Transport en macOS, OpenSSL en Linux) sin dependencias de compilación C/NASM adicionales y respetando el almacén de certificados del sistema operativo.
- GPUI `0.3.0` ejecuta su bucle asíncrono sobre `smol`, no sobre Tokio; `ureq::Agent` (`Clone + Send + Sync`) evita incrustar un segundo runtime async (`tokio`/`hyper`/`h2`) y habilita lectura en streaming de SSE mediante `Body::into_reader()` + `BufReader`.
- **Reglas obligatorias de API en `ureq 3.6.0`:**
  - Configurar explícitamente `TlsConfig::builder().provider(TlsProvider::NativeTls).build()` (ya que `ureq` nunca selecciona `NativeTls` automáticamente).
  - Activar `.http_status_as_error(false)` para inspeccionar el cuerpo JSON `ApiErrorEnvelope` en respuestas `4xx`/`5xx`.
  - Documentar la semántica de `timeout_recv_body` en `ureq 3.6.0` (presupuesto total de lectura, no por *chunk*): el `Agent` SSE usa un presupuesto acotado de lectura + bandera cooperativa `AtomicBool` + espera interrumpible por `Condvar::wait_timeout` (nunca `thread::sleep` sin cancelación) para que el cierre de la app salga de inmediato sin bloquear hilos.
  - Si `/v1/sync/stream` devuelve `404`/`405` (SSE opcional deshabilitado), `SseClient`/`SyncWorker` degrada limpiamente a polling periódico de respaldo; al reconectar SSE tras una caída de Wi-Fi, emite un evento inmediato de sincronización *catch-up*.

### 3. Seguridad de Sesión, Frontera de Dos Repositorios y Garage S3
- Los tokens `accessToken` y `refreshToken` se guardan únicamente en el llavero nativo del SO mediante `SessionStore` (`KeyringSessionStore` sobre `keyring = "=3.6.3"`), nunca en SQLite (`local_meta` solo almacena metadatos no secretos: `device_id` UUID y `last_sse_event_id`) ni en archivos de texto plano, y se redactan en todas las implementaciones `Debug` y trazas.
- `ApiHttpClient` exige esquema `https://`, salvo lista explícita de loopback (`http://127.0.0.1` y `http://localhost`) para entorno de desarrollo local y pruebas de integración.
- `GET /v1/workspaces/current` permite resolver el `workspace_id` durante el bootstrap inicial (cuando `X-Workspace-Id` aún no existe localmente); todas las rutas `/v1/sync/*` y `/v1/media/*` exigen `X-Workspace-Id` obligatorio.
- `GarageMediaClient` emplea un `ureq::Agent` aislado que jamás añade `Authorization`, `X-Workspace-Id` ni `X-Device-Id` en `PUT`/`GET` hacia URLs prefirmadas de Garage S3 (únicamente envía `requiredHeaders` entregados por `POST /v1/media/presign-upload`), preservando la firma SigV4 y el aislamiento estricto de credenciales.
- Los archivos descargados desde `presign-download` se guardan bajo `<app_data>/magatzem/media_cache/` (con override `MAGATZEM_MEDIA_CACHE_DIR`) usando nombres sanitizados `<media_id>.<ext>` sin *path traversal*, escritura atómica archivo temporal + rename, estado `cached_only`, y purga segura `purge_cached_only_media` que jamás elimina `local_pending`, `uploading` ni `failed`.
- `magatzem-api` mantiene la propiedad exclusiva de `contracts/api-v1/`. `magatzem` prepara la carpeta `contracts/api-v1/` y su verificador automático sin inventar artefactos del backend.

### 4. Garantías Offline-First, Swap Atómico de Cursor, `depends_on` y Política de Conflictos
- **Swap atómico de cursor + recibos + cambios (sin parpadeo de saldos ni saltos de cursor):** `POST /v1/sync/operations` (`docs/api-v1.md` §2.9) devuelve `{ operationId, status: "applied", cursor }` sin incluir `updated_balances`. Por ello `sync_state.last_cursor` **jamás** avanza antes de proyectar `*_view`: cuando un lote retorna operaciones `Applied`, `SyncEngine` mantiene el cursor local en `C_prev`, consulta `GET /v1/sync/changes?cursor=C_prev` y llama a `apply_changes_and_clear_applied_ops` en **una única transacción `BEGIN IMMEDIATE`** (proyectando los nuevos saldos/lotes en `*_view`, borrando las filas `Applied` de `sync_outbox` + `local_intents` en cascada, y avanzando `sync_state.last_cursor`). Si la red cae a mitad del paso, la idempotencia por `operation_id` UUIDv7 permite reintentar en el siguiente ciclo sin duplicar movimientos ni mostrar saldos obsoletos.
- **Cobertura completa de las 13 tablas `*_view` y guarda multi-workspace:** `SnapshotProjection` (con defaults retrocompatibles para pruebas de Fase 1) y `apply_sync_changes` proyectan las 13 tablas `*_view` definidas en `0001_init.sql`. Si SQLite ya tiene proyectado `workspace_id = W1` en `workspace_context_view`, cualquier snapshot o sesión de `W2 != W1` es rechazado con `WorkspaceMismatch` para evitar mezcla de `sync_outbox` entre workspaces.
- **Resync completo ante invalidación de cursor y revocación de permisos:** ante `HTTP 410 Gone` o indicador `requiresSnapshot` del servidor (p. ej. tras `SetMemberPermissions` o compactación del log), `SyncEngine` ejecuta `GET /v1/sync/snapshot` preservando `sync_outbox`, `local_intents` y `media_cache_queue`. Si `GET /v1/workspaces/current` o `/v1/sync/*` reporta revocación de `inventory_read` (`403 FORBIDDEN_PERMISSION`), actualiza `workspace_context_view`, pausa SSE sin bucles de reintento y avisa al operador.
- **Recuperación tras caídas y seguridad en `depends_on_json`:** al arrancar, `recover_in_flight_sync_queues()` devuelve `sending` → `pending` y `uploading` → `local_pending`. `claim_ready_outbox_batch` solo reclama operaciones con cero dependencias sin resolver en `sync_outbox` o no-`confirmed` en `media_cache_queue` (y `SyncEngine` itera hasta un máximo acotado de rondas por ciclo para drenar cadenas). Ninguna llamada HTTP/Garage retiene `Mutex<Storage>`.
- **Conciliación de conflictos («Por revisar»):** reintentar un conflicto nunca reutiliza el mismo `operationId` (evitando recibir de nuevo el recibo cacheado en `sync_operation_receipts`): exige lectura fresca del servidor, valida permiso `inventory_manage` para `ResolveEscalatedSyncConflict` (*online-only*) o genera un nuevo `operationId` UUIDv7. Al descartar una operación padre en conflicto, se protegen los hijos que la referencian en `depends_on_json` (impidiendo hijos huérfanos en `sync_outbox` mediante validación o descarte en cascada atómico).

### 5. Decisiones UX (`laws-of-ux`) para «Por revisar» y Panel de Sesión (`T13`)
- **Sincronización silenciosa:** el tráfico normal en segundo plano no muestra insignias ni toasts técnicos; la tarjeta superior «Por revisar» aparece solo cuando `pending_review + failed_media > 0`.
- **Von Restorff Effect y no solo color:** cada fila en «Por revisar» (conflictos/rechazos y medios fallidos) combina ícono + etiqueta textual (`✕ Saldo insuficiente`, `⚠ Versión desactualizada`, `⊘ Sin permiso`, `✕ Error de subida`) y aplica `tabular-nums` (`gpui::FontFeatures`) a cantidades, deltas, intentos y fechas.
- **Hick's Law y Fitts's Law:** cada entrada ofrece acciones claras (`↻ Reintentar` / `↻ Reintentar subida` como acción primaria y `Descartar` separada como acción secundaria, altura mínima `36px`).
- **Enrutado explícito de foco de teclado en GPUI (`FocusTarget`):** `DailyDashboardView` introduce `FocusTarget` (`Search | LoginEmail | LoginPassword`) para que escribir credenciales en el panel de login jamás contamine `search_query` ni dispare el decodificador HID de código de barras; la contraseña se enmascara (`••••••`), `Tab` alterna campos, `Enter` envía el formulario y `Escape` limpia o cierra limpiamente.
- **Doherty Threshold:** la conciliación de conflictos y el login corren fuera del hilo UI de GPUI, mostrando progreso acotado sin congelar la lista del tablero.

### 6. Contratos Compartidos a Congelar Primero y Alcance de Verificaciones
- **Contratos a congelar en Fase 2A (`T01`–`T04`) antes de las fases siguientes:**
  - `Cargo.toml`, `Cargo.lock` y `crates/magatzem-sync/src/contracts.rs` (dueño: `T01`).
  - `contracts/api-v1/README.md` y `crates/magatzem-sync/src/contract_check.rs` (dueño: `T02`).
  - `crates/magatzem-storage/src/migrations/0002_local_meta.sql`, `projector.rs`, `outbox.rs`, `media_queue.rs` y `queries.rs` (dueños: `T03`–`T04`).
- **Verificaciones dentro de Fase 2:** pruebas unitarias puras de contrato/parser SSE/backoff, pruebas de conformidad para `contracts/api-v1/`, pruebas de persistencia y recuperación SQLite tras cierre/reapertura, pruebas de integración HTTP/SSE/Garage contra servidores mock locales en proceso y pruebas *headless* `#[gpui::test]` en `magatzem-ui` y `magatzem-desktop`.
- **Fuera de verificación en Fase 2:** instancia real de `magatzem-api` + PostgreSQL, clúster Garage S3 en vivo y hardware móvil (`magatzem-mobile`).

## Dependency Order

```text
T01 (Deps fijadas + DTOs api-v1 en magatzem-sync)
 ├──> T02 (Soporte contracts/api-v1/ + contract_check)
 └──> T05 (SessionStore keyring + AuthManager JWT single-flight)
       └──> T06 (ApiHttpClient ureq/native-tls)
             ├──> T07 (SseClient /v1/sync/stream + backoff interrumpible)
             └──> T08 (GarageMediaClient presign PUT/confirm/GET)
                   │
T03 (Storage: 0002_local_meta, 13 *_view, apply_sync_changes, swap atómico)
 └──> T04 (Storage: recovery, claim depends_on, caché medios y failed_media)
       │
       ├──[C01 tras T01–T04]
       ├──[C02 tras T05–T07]
       └──(T04 + T08)──> T09 (MediaQueueWorker + desbloqueo depends_on)
                           └──[C03 tras T08–T09]
                                 └──(T04 + T07 + T09)──> T10 (SyncEngine + mapper)
                                                           └──> T11 (Conciliación real Por revisar)
                                                                 └──[C04 tras T10–T11]
                                                                       └──> T12 (SyncWorker + bootstrap remoto desktop) ──┐
T13 (UI: review_panel + panel sesión con FocusTarget en magatzem-ui) ─────────────────────────────────────────────────┴──> T14 (Cableado DesktopRootView + #[gpui::test] E2E)
                                                                                                                             └──> [C05: Fin Fase 2 (Opción A)]
```

*Regla operativa:* se mantendrá a lo sumo una tarea `In progress` a la vez salvo autorización explícita del usuario. Antes de solicitar aprobación en cada checkpoint (`C01`–`C05`), se ejecutarán `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets -- -D warnings` (0 advertencias) y una auditoría profunda en dos ejes (`Standards` y `Spec` con `code-review`), corrigiendo cualquier hallazgo y volviendo a verificar.

## Task List

### Phase 2A: Contratos `api-v1`, Dependencias Fijadas y Primitivas SQLite para Sync
- [x] T01: Fijar dependencias HTTPS/keyring/crypto/channel y contratos DTO `api-v1` en `magatzem-sync`
- [x] T02: Implementar soporte de contrato *vendored* `contracts/api-v1` y validador de conformidad
- [x] T03: Añadir migración `0002_local_meta.sql`, proyección completa de las 13 tablas `*_view`, `apply_sync_changes` y swap atómico en `magatzem-storage`
- [x] T04: Añadir primitivas de colas (`recover_in_flight_sync_queues`, `claim_ready_outbox_batch`, caché de medios y `failed_media`) en `magatzem-storage`

### C01: Después de T01–T04 (Contratos, dependencias fijadas y primitivas SQLite listas)
- [x] `cargo tree -d` confirma única versión de `gpui` (`0.3.0`), `gpui_platform` (`0.3.0`), `rusqlite` (`0.44.0`) y ausencia de `aws-lc-rs`; `cargo tree -p magatzem-core` confirma pureza total
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo entorno MSVC
- [x] Auditoría en dos ejes (`Standards` y `Spec`) aprobada sin hallazgos pendientes
- [x] Revisión y confirmación del usuario en checkpoint

### Phase 2B: Autenticación JWT, Almacenamiento Seguro de Sesión y Cliente HTTPS/SSE
- [x] T05: Implementar `SessionStore` nativo (`keyring`) y `AuthManager` JWT con refresh rotatorio *single-flight*
- [x] T06: Implementar `ApiHttpClient` (`ureq 3.6.0` + `native-tls`) para auth, bootstrap de workspace y sync
- [x] T07: Implementar `SseClient` para `GET /v1/sync/stream` con parser WHATWG, `Last-Event-ID`, backoff interrumpible y degradación elegante

### C02: Después de T05–T07 (Auth JWT, Keyring, Cliente HTTPS `/v1` y SSE verificados)
- [x] Pruebas de integración contra mock HTTP/SSE local cubren login, refresh *single-flight* en `401`, bootstrap `/v1/workspaces/current`, snapshot, changes, operations, SSE `Last-Event-ID`, backoff y parada cooperativa
- [x] Verificación de seguridad: tokens redactados en `Debug`/logs, nunca en SQLite (`local_meta` solo metadatos no secretos), y rechazo de URLs no-HTTPS fuera de loopback
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan
- [x] Auditoría en dos ejes (`Standards` y `Spec`) aprobada sin hallazgos pendientes
- [x] Revisión y confirmación del usuario en checkpoint

### Phase 2C: Medios con Garage S3 por URLs Prefirmadas y Desbloqueo `depends_on`
- [x] T08: Implementar `GarageMediaClient` para `presign-upload`, `PUT` directo aislado, `confirm` y `presign-download` con caché atómica
- [x] T09: Implementar `MediaQueueWorker` sobre `media_cache_queue` y desbloqueo verificado de `depends_on_json`

### C03: Después de T08–T09 (Flujo Garage S3 prefirmado y encadenamiento `depends_on` verificados)
- [x] Pruebas verifican flujo completo de 3 pasos en Garage, descarga cacheada atómica bajo `media_cache/`, purga segura (`cached_only`) y desbloqueo de `sync_outbox` tras `confirmed`
- [x] Verificación de aislamiento: el `PUT`/`GET` a Garage nunca envía `Authorization`, `X-Workspace-Id` ni `X-Device-Id`
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan
- [x] Auditoría en dos ejes (`Standards` y `Spec`) aprobada sin hallazgos pendientes
- [x] Revisión y confirmación del usuario en checkpoint

### Phase 2D: Orquestador de Sincronización Silenciosa y Conciliación Real de «Por revisar»
- [x] T10: Implementar `mapper.rs` y `SyncEngine` para ciclo atómico snapshot, changes, medios y push de outbox (con fallback de cursor y revocación de permisos)
- [x] T11: Implementar conciliación real de conflictos (`ResolveEscalatedSyncConflict`, nuevo `operationId` UUIDv7, protección de dependientes al descartar y reencolado de medios fallidos)

### C04: Después de T10–T11 (Motor de sync y conciliación real de conflictos verificados)
- [x] Ciclo completo mock E2E (`-1/+1` offline → subida de medio → push batch + swap atómico de cursor → pull incremental → resync ante `410` → conciliación de `INSUFFICIENT_STOCK`/`VERSION_CONFLICT`) verificado
- [x] Recuperación tras reinicio con filas interrumpidas en `sending` / `uploading` verificada sin bloqueos ni pérdida de datos
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan
- [x] Auditoría en dos ejes (`Standards` y `Spec`) aprobada sin hallazgos pendientes
- [x] Revisión y confirmación del usuario en checkpoint

### Phase 2E: Integración No Bloqueante en Escritorio GPUI (`magatzem-ui` + `magatzem-desktop`)
- [x] T12: Integrar `SyncWorker`, escucha SSE/polling y bootstrap remoto sobre base vacía (`workspace_id: Option<Uuid>`) en `magatzem-desktop`
- [x] T13: Construir panel accionable «Por revisar» (conflictos + medios fallidos) y panel de sesión con enrutado explícito de foco (`FocusTarget`) en `magatzem-ui`
- [x] T14: Conectar `SyncWorker`, conciliación «Por revisar» y autenticación en `DesktopRootView` con pruebas *headless* `#[gpui::test]` E2E

### C05: Después de T12–T14 (Cierre de Fase 2 — Opción A)
- [x] Toda la suite `cargo test --workspace --locked` (incluyendo `#[gpui::test]` e integración E2E mock) pasa con 0 fallos (`102/102` pruebas)
- [x] `cargo clippy --workspace --all-targets -- -D warnings` pasa con 0 advertencias
- [x] Escritorio opera 100% offline sin `MAGATZEM_API_URL`, soporta bootstrap remoto en BD vacía con `MAGATZEM_API_URL`, sincroniza silenciosamente y concilia conflictos/medios reales en «Por revisar» sin bloquear el hilo UI
- [x] Auditoría final en dos ejes (`Standards` y `Spec`) aprobada sin hallazgos pendientes
- [x] Revisión final del usuario para cerrar Fase 2 (Opción A)

## Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| `aws-lc-rs` exige `cmake`/`nasm` ausentes en Windows BuildTools MSVC | High | Fijar `ureq = "=3.6.0"` con `default-features = false` y features `["native-tls", "gzip", "json"]`, configurando explícitamente `TlsProvider::NativeTls` |
| Avance prematuro de `sync_state.last_cursor` al recibir `Applied` sin balances en `POST /v1/sync/operations` (parpadeo a saldo obsoleto o pérdida de deltas) | High | Ejecutar `GET /v1/sync/changes?cursor=C_prev` y proyectar + limpiar outbox + avanzar `last_cursor` en una sola transacción `BEGIN IMMEDIATE` (`apply_changes_and_clear_applied_ops`) |
| Deriva en payloads exactos antes de que `magatzem-api` exporte `contracts/api-v1/` (p. ej. `ResolveEscalatedSyncConflict` o estructura de `sync/changes`) | High | Alinear 1:1 con `docs/api-v1.md` y `docs/database-schema.md`, encapsular DTOs/mapeo en `contracts.rs` y validar automáticamente en cuanto `contracts/api-v1/` contenga artefactos reales |
| Fuga de cabeceras `Authorization`/`X-Workspace-Id` en `PUT`/`GET` prefirmados a Garage S3 | High | Usar un `ureq::Agent` aislado en `GarageMediaClient` que envíe exclusivamente `requiredHeaders` y añadir prueba unitaria/integración que rechace cabeceras de API |
| Contaminación cruzada de `sync_outbox` si el usuario inicia sesión en otro `workspace_id` sobre la misma BD SQLite | High | Validar `workspace_id` único en `workspace_context_view` y abortar con `WorkspaceMismatch` si el remoto difiere del local mientras exista estado previo |
| Reenvío del mismo `operationId` tras `conflict` devolviendo recibo cacheado en `sync_operation_receipts` o hijos huérfanos en `depends_on_json` al descartar | Medium | Prohibir reuso de `operationId` en reintentos de conflicto (emitir nuevo UUIDv7 tras lectura fresca) y proteger dependientes en `depends_on_json` al descartar en `BEGIN IMMEDIATE` |
| Bloqueo del hilo UI de GPUI, fuga de teclado al escribir contraseña/email o retención de `Mutex<Storage>` durante I/O | High | Aislar toda red en `SyncWorker` (`std::thread` + `smol::channel`), mantener `Mutex<Storage>` solo en transacciones SQLite breves y usar `FocusTarget` explícito en `DailyDashboardView` |
| Cuelgue al cerrar la aplicación por lectura SSE bloqueante o fallo de arranque sobre BD vacía con `MAGATZEM_API_URL` | Medium | Usar presupuesto acotado de lectura + `AtomicBool` + `Condvar` en `SseClient`, y soportar `workspace_id: Option<Uuid>` en `DesktopAppService` para bootstrap remoto limpio |
| Dependencia del llavero real del SO (`keyring`) en tests automatizados o entornos sin sesión gráfica | Medium | Abstraer tras trait `SessionStore`, usar `InMemorySessionStore` en toda la suite automática y probar `KeyringSessionStore` de forma explícita/manual |

## Open Questions

1. **Transporte HTTP/TLS (`ureq = "=3.6.0"` con `native-tls`):** ¿Confirmas usar `ureq = "=3.6.0"` con `native-tls` (SChannel en Windows, sin `cmake`/`nasm`/`aws-lc-rs` ni segundo runtime Tokio)? *(Recomendado por defecto en este plan).*
2. **Almacenamiento seguro de tokens (`keyring = "=3.6.3"`):** ¿Confirmas guardar `accessToken` y `refreshToken` exclusivamente en el llavero nativo del SO vía `keyring = "=3.6.3"`, nunca en SQLite (`local_meta` solo guardará `device_id` y `last_sse_event_id`), utilizando `InMemorySessionStore` en las pruebas automatizadas? *(Recomendado por defecto).*
3. **Contrato provisional de `ResolveEscalatedSyncConflict` (`T11`):** Dado que `magatzem-api` aún no ha exportado `contracts/api-v1/`, ¿confirmas encapsular el endpoint y payload de resolución escalada en un adaptador dedicado (`contracts.rs`/`reconcile.rs`) listo para ajustarse 1:1 en cuanto `magatzem-api` publique sus esquemas? *(Recomendado por defecto).*
4. **Modo de conexión y bootstrap en `magatzem-desktop` (`T12`/`T13`):** ¿Confirmas que `magatzem-desktop` arranque 100% *offline* (con semilla demo en desarrollo y sin banner de login) cuando no se configure `MAGATZEM_API_URL`, y cuando sí esté configurado abra con `workspace_id: Option<Uuid>` sin semilla demo para autenticar y descargar el primer snapshot remoto? *(Recomendado por defecto).*
