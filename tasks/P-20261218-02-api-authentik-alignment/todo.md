# Task List: P-20261218-02-api-authentik-alignment

**Plan:** [plan.md](plan.md)
**Updated:** 2026-12-18

## T01: Copiar `contracts/api-v1/` desde `magatzem-api` y alinear `docs/{api-v1.md,database-schema.md}`

**Status:** Done

**Description:** Vendorear en `D:\Github\magatzem\contracts\api-v1\` los 4 artefactos autoritativos exportados por `magatzem-api` (`openapi.json`, `schemas.json`, `error-codes.json`, `sync-operations.json`), actualizar `contracts/api-v1/README.md` documentando el conjunto exportado, y alinear `docs/api-v1.md` y `docs/database-schema.md` con goauthentik OIDC (`GET /v1/auth/config`, `GET /v1/auth/me`, eliminación de `/v1/auth/login` y `/v1/auth/refresh`, `X-Workspace-Id` obligatorio en `/v1/workspaces/current`, `WorkspaceRole::Integration`, `INTERNAL_ERROR`, `generatedAt`, `nextCursor`, `message` en recibos y `DecimalCoord`).

**Acceptance criteria:**
- [x] Los 4 archivos JSON en `D:\Github\magatzem\contracts\api-v1\` coinciden byte a byte con `D:\Github\magatzem-api\contracts\api-v1\`.
- [x] `D:\Github\magatzem-api` permanece intacto (cero archivos modificados o creados).
- [x] `docs/api-v1.md`, `docs/database-schema.md` y `contracts/api-v1/README.md` reflejan con exactitud el contrato exportado y las convenciones locales SQLite (`role` con `'integration'`).

**Verification:**
- [x] Manual check: Comparar hashes SHA-256 de los 4 JSON entre `magatzem-api/contracts/api-v1/` y `magatzem/contracts/api-v1/`.

**Dependencies:** None

**Files likely touched:**
- `contracts/api-v1/README.md`
- `contracts/api-v1/openapi.json`
- `contracts/api-v1/schemas.json`
- `contracts/api-v1/error-codes.json`
- `contracts/api-v1/sync-operations.json`
- `docs/api-v1.md`
- `docs/database-schema.md`

**Estimated scope:** S

---

## T02: Actualizar `contract_check.rs` para validar los 4 archivos reales de `contracts/api-v1/`

**Status:** Done

**Description:** Endurecer `crates/magatzem-sync/src/contract_check.rs` para parsear y verificar de forma estricta los 4 artefactos vendoreados en `contracts/api-v1/`: los 13 valores de `ErrorCode` (incluyendo `INTERNAL_ERROR`), esquemas `AuthPublicConfig`, `UserProfile`, `WorkspaceSummary`, `WorkspaceContext`, `SyncSnapshot.generatedAt`, `SyncChangesResult.nextCursor`, `SyncOperationReceipt.message`, `Location.mapX`/`mapY` (`DecimalCoord`), rutas Fase 1 en `openapi.json` (`GET /v1/auth/config`, `GET /v1/auth/me`, `GET /v1/workspaces/current`, `GET /v1/sync/snapshot`, `GET /v1/sync/changes`, `POST /v1/sync/operations`, ausencia de `/v1/auth/login` y `/v1/auth/refresh`), y las 10 acciones batch de Fase 1 + acciones *online-only*/Fase 2 en `sync-operations.json`.

**Acceptance criteria:**
- [x] `contract_check` verifica automáticamente los 4 archivos reales mediante `include_str!` / ruta relativa al manifiesto del crate en `cargo test`.
- [x] Las pruebas fallan explícitamente si falta un código de error, ruta clave o campo crítico (`generatedAt`, `nextCursor`, `message`, `DecimalCoord`) en fixtures de regresión.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync contract_check --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-sync/src/contract_check.rs`

**Estimated scope:** M

---

## C01: Después de T01–T02 (Contratos autoritativos vendoreados y validados)
- [x] Los 4 JSON en `contracts/api-v1/` coinciden byte a byte con `magatzem-api` sin tocar `magatzem-api`
- [x] `contract_check`, `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Auditoría en dos ejes (`Standards` y `Spec`) aprobada sin hallazgos pendientes
- [x] Revisión y confirmación del usuario en checkpoint

---

## T03: Añadir `WorkspaceRole::Integration`, `ApiErrorCode::InternalError` y migración SQLite `0003_workspace_role_integration.sql`

**Status:** Done

**Description:** Añadir `WorkspaceRole::Integration` (`"integration"`) y `ApiErrorCode::InternalError` (`"INTERNAL_ERROR"`) en `crates/magatzem-core/src/types.rs` manteniendo `magatzem-core` 100% puro; crear `crates/magatzem-storage/src/migrations/0003_workspace_role_integration.sql` para recrear `workspace_context_view` dentro de `BEGIN IMMEDIATE` ampliando `CHECK (role IN ('owner', 'member', 'integration'))` y actualizar `migrations.rs` más los tests de esquema/permisos en `magatzem-storage`.

**Acceptance criteria:**
- [x] `WorkspaceRole::Integration` serializa/deserializa como `"integration"` y no es tratado como `Owner` en validaciones de permisos o UI.
- [x] `ApiErrorCode::InternalError` serializa/deserializa como `"INTERNAL_ERROR"`.
- [x] La migración `0003_workspace_role_integration.sql` preserva datos existentes, amplía el `CHECK` de `workspace_context_view.role` de manera idempotente y pasa las pruebas de `migrations.rs` y `persistence_tests.rs`.
- [x] `cargo tree -p magatzem-core` confirma ausencia total de GPUI, SQLite, red, `getrandom`, `chrono/clock` o `windows-link`.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-core -p magatzem-storage --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

**Dependencies:** T02

**Files likely touched:**
- `crates/magatzem-core/src/types.rs`
- `crates/magatzem-storage/src/migrations/0003_workspace_role_integration.sql`
- `crates/magatzem-storage/src/migrations.rs`
- `crates/magatzem-storage/tests/persistence_tests.rs`

**Estimated scope:** S

---

## T04: Corregir DTOs de Sync Fase 1 (`generatedAt`, `nextCursor`, `message`, `DecimalCoord`, `WorkspaceContext.status`) y avance de cursor

**Status:** Done

**Description:** Alinear los DTOs de sync en `crates/magatzem-sync` (`lib.rs`, `contracts.rs`, `mapper.rs`, `engine.rs`, `http_client.rs`, `reconcile.rs`) con los esquemas exportados: `SyncSnapshotResponse.generated_at` (`"generatedAt"`), `SyncChangesResponse.next_cursor` (`"nextCursor"`) usado por `SyncEngine` para avanzar `sync_state.last_cursor`, `SyncOperationReceipt.message` (`"message"`) + `details` opcional, `LocationDto.map_x`/`map_y` aceptando `DecimalCoord` string (y validando finitud al convertir a `Option<f64>`), `WorkspaceCurrentDto.status` opcional, compatibilidad `"inventory_movement"` y decodificación de `INTERNAL_ERROR` en `ApiErrorEnvelope`.

**Acceptance criteria:**
- [x] `SyncSnapshotResponse` deserializa `generatedAt` de `contracts/api-v1/schemas.json` y mantiene `locations`, `suppliers`, `items`, `itemUoms`, `stockBalances`, `batches` + colecciones Fase 2 con `#[serde(default)]`.
- [x] `SyncChangesResponse` lee `cursor` y `nextCursor`, y `SyncEngine` avanza el cursor usando `nextCursor` (nunca quedando estancado en el cursor solicitado).
- [x] `SyncOperationReceipt` lee `message` y `details` según `schemas.json`, conservando el mensaje del servidor en `sync_outbox` / «Por revisar».
- [x] `LocationDto` deserializa `mapX`/`mapY` como `DecimalCoord` string (ej. `"12.50"`) y `mapper.rs` rechaza cadenas no numéricas o no finitas.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

**Dependencies:** T03

**Files likely touched:**
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/contracts.rs`
- `crates/magatzem-sync/src/mapper.rs`
- `crates/magatzem-sync/src/engine.rs`
- `crates/magatzem-sync/src/http_client.rs`
- `crates/magatzem-sync/src/reconcile.rs`
- `crates/magatzem-sync/tests/sync_engine_integration.rs`
- `crates/magatzem-sync/tests/http_sse_integration.rs`

**Estimated scope:** M

---

## C02: Después de T03–T04 (Esquema local y contrato wire Sync Fase 1 alineados)
- [x] `cargo tree -p magatzem-core` confirma 100% pureza; `0003_workspace_role_integration.sql` verificada
- [x] Pruebas unitarias e integración validan `generatedAt`, avance por `nextCursor`, `message` + `details`, `DecimalCoord` y `INTERNAL_ERROR`
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Auditoría en dos ejes (`Standards` y `Spec`) aprobada sin hallazgos pendientes
- [x] Revisión y confirmación del usuario en checkpoint

---

## T05: Definir contratos OIDC/Auth (`/v1/auth/config`, `/v1/auth/me`, Discovery, Token), retirar `login`/`refresh` obsoletos y ampliar `StoredSession`

**Status:** Done

**Description:** Actualizar `crates/magatzem-sync/src/contracts.rs` y `session_store.rs` para introducir `AuthPublicConfigDto`, `UserProfileDto`, `WorkspaceSummaryDto`, `OidcDiscoveryDocument` y `OidcTokenResponse`, eliminar los DTOs obsoletos `LoginRequest` y `RefreshRequest`, y ampliar `StoredSession` con `refresh_token: Option<String>` más metadatos OIDC (`token_endpoint`, `client_id`, `issuer_url`, `user_full_name`) manteniendo redacción estricta de secretos en `Debug`.

**Acceptance criteria:**
- [x] `contracts.rs` modela exactamente `AuthPublicConfig`, `UserProfile`, `WorkspaceSummary` de `schemas.json`, más OIDC Discovery y Token Response RFC 6749/OIDC.
- [x] `StoredSession` soporta sesiones con y sin `refresh_token`, almacena `token_endpoint` / `client_id` / `issuer_url` para refresh posterior y redacta `access_token` y `refresh_token` en `Debug`.
- [x] No quedan referencias activas a `LoginRequest` o `RefreshRequest` en el workspace.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync session_store --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

**Dependencies:** T04

**Files likely touched:**
- `crates/magatzem-sync/Cargo.toml`
- `Cargo.lock`
- `crates/magatzem-sync/src/contracts.rs`
- `crates/magatzem-sync/src/session_store.rs`
- `crates/magatzem-sync/src/error.rs`

**Estimated scope:** S

---

## T06: Implementar `oidc.rs` (Discovery, PKCE `S256` RFC 7636, loopback RFC 8252 con `StopSignal`, intercambio y refresh `send_form`) y adaptar `AuthManager`

**Status:** Done

**Description:** Crear `crates/magatzem-sync/src/oidc.rs` con soporte completo para el Flujo goauthentik OIDC: descarga y validación de `{issuerUrl}/.well-known/openid-configuration` (exigiendo `https://` o loopback), generación de PKCE `S256` (`code_verifier` y `state` CSPRNG con `sha2` + base64url mínimo propio, sin crates nuevos), listener HTTP loopback `127.0.0.1:0` o `redirect_uri` loopback explícita con cancelación cooperativa (`StopSignal`), verificación estricta de `state`, respuesta HTML limpia con `Cache-Control: no-store`, intercambio `authorization_code` y refresco `refresh_token` vía `ureq 3.6.0` `RequestBuilder::send_form` (`application/x-www-form-urlencoded`). Actualizar `crates/magatzem-sync/src/auth.rs` para que `AuthManager` y `TokenRefresher` refresquen contra Authentik en *single-flight*.

**Acceptance criteria:**
- [x] `oidc.rs` calcula el reto PKCE `S256` conforme a RFC 7636, valida `issuer` y URLs (`https://` o loopback), verifica `state` exactamente y soporta parada limpia ante `StopSignal`/timeout sin bloquear hilos.
- [x] `TokenRefresher` recibe `token_endpoint`, `client_id` y `refresh_token` de `StoredSession`, conserva la serialización *single-flight* de `AuthManager`, preserva el `refresh_token` previo si el IdP no rota uno nuevo y limpia la sesión ante fallo `400`/`401`/`invalid_grant` o ausencia de `refresh_token`.
- [x] Cero dependencias nuevas agregadas a `Cargo.toml`/`Cargo.lock` (solo feature `v4` de `uuid = "=1.29.3"` en `magatzem-sync` si se usa `Uuid::new_v4()`, manteniendo `magatzem-core` intacto).

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync oidc auth --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

**Dependencies:** T05

**Files likely touched:**
- `crates/magatzem-sync/src/lib.rs`
- `crates/magatzem-sync/src/oidc.rs`
- `crates/magatzem-sync/src/auth.rs`

**Estimated scope:** M

---

## T07: Implementar `fetch_auth_config`, `fetch_auth_me`, `current_workspace(workspace_id)` estricto y bootstrap multi-workspace en `SyncEngine`

**Status:** Done

**Description:** Reemplazar en `crates/magatzem-sync/src/http_client.rs` los métodos `login` por `fetch_auth_config()` (`GET /v1/auth/config` público), `fetch_auth_me()` (`GET /v1/auth/me` autenticado sin `X-Workspace-Id`) y `current_workspace(workspace_id: Uuid)` (enviando siempre `X-Workspace-Id`). Actualizar `SyncEngine::pull_workspace_state` (`engine.rs`) y `reconcile.rs` para descubrir workspaces mediante `GET /v1/auth/me` cuando la BD local esté sin vincular (autoseleccionando si hay 1 activo o coincide `MAGATZEM_WORKSPACE_ID`, devolviendo `SyncError::WorkspaceSelectionRequired { workspaces }` si hay múltiples, y manteniendo intacta la guarda `WorkspaceMismatch` si la BD ya estaba vinculada).

**Acceptance criteria:**
- [x] `ApiHttpClient` jamás llama a `/v1/auth/login` o `/v1/auth/refresh`, jamás envía `X-Workspace-Id` en `GET /v1/auth/me` y siempre envía `X-Workspace-Id` en `GET /v1/workspaces/current`.
- [x] En BD vacía, `SyncEngine` resuelve `workspace_id` vía `GET /v1/auth/me`, respeta `preferred_workspace_id` (`MAGATZEM_WORKSPACE_ID`), emite `WorkspaceSelectionRequired` con la lista de `WorkspaceSummaryDto` si hay ambigüedad, y preserva `WorkspaceMismatch` cuando ya existe workspace local.
- [x] El `TokenRefresher` interno de `ApiHttpClient` refresca mediante el `token_endpoint` de `StoredSession` en `oidc.rs` ante expiración o `401 Unauthorized`.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-sync --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

**Dependencies:** T06

**Files likely touched:**
- `crates/magatzem-sync/src/error.rs`
- `crates/magatzem-sync/src/http_client.rs`
- `crates/magatzem-sync/src/engine.rs`
- `crates/magatzem-sync/src/reconcile.rs`
- `crates/magatzem-sync/tests/http_sse_integration.rs`
- `crates/magatzem-sync/tests/sync_engine_integration.rs`

**Estimated scope:** M

---

## C03: Después de T05–T07 (Flujo OIDC PKCE y bootstrap `/v1/auth/me` verificados)
- [x] Pruebas contra mock Authentik OIDC + API Fase 1 cubren Discovery, PKCE `S256`, `state`, intercambio de código, refresh *single-flight* en `token_endpoint` y `GET /v1/auth/me`
- [x] Confirmado que `X-Workspace-Id` falta en `/v1/auth/me`, es obligatorio en `/v1/workspaces/current`, y `WorkspaceMismatch` protege BD vinculada
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Auditoría en dos ejes (`Standards` y `Spec`) aprobada sin hallazgos pendientes
- [x] Revisión y confirmación del usuario en checkpoint

---

## T08: Actualizar `magatzem-ui` con panel de flujo goauthentik (sin contraseña), selector de workspace y aviso claro ante `404` en `/resolve`

**Status:** Done

**Description:** Adaptar `crates/magatzem-ui` (`dashboard.rs`, `review_panel.rs`, `lib.rs`, `dashboard_tests.rs`) cumpliendo `laws-of-ux`: retirar los campos email/contraseña (`LoginCredentials`, `LoginEmail`, `LoginPassword`) y mostrar un panel compacto de sesión **goauthentik** con botón primario «Iniciar sesión con Authentik», estado en curso «Esperando confirmación en el navegador…» con botón «Cancelar», selector compacto cuando el usuario pertenezca a varios workspaces activos, e ícono + texto en mensajes de error/estado. En `review_panel.rs`, mantener íntegramente «Descartar local» y «Reintentar tras actualizar», conservando el flujo limpio ante avisos de Fase 1 cuando `/resolve` no esté disponible.

**Acceptance criteria:**
- [x] `magatzem-ui` no contiene formularios de contraseña ni dependencias prohibidas (`gpui_platform`, `rusqlite`, `ureq`, `magatzem-sync`, `smol`).
- [x] Los controles de sesión («Iniciar sesión con Authentik», «Cancelar» y botones de workspace) miden `>= 36px`, muestran estado con texto + ícono y no interceptan escritura en búsqueda cuando el panel está oculto.
- [x] Pruebas *headless* `#[gpui::test]` en `magatzem-ui` cubren inicio/cancelación de sesión Authentik, selección de workspace y conciliación de «Por revisar».

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-ui --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

**Dependencies:** T07

**Files likely touched:**
- `crates/magatzem-ui/src/lib.rs`
- `crates/magatzem-ui/src/dashboard.rs`
- `crates/magatzem-ui/src/review_panel.rs`
- `crates/magatzem-ui/tests/dashboard_tests.rs`

**Estimated scope:** M

---

## T09: Cablear flujo goauthentik (`cx.open_url`, `StartAuthentikLogin`/`CancelAuthentikLogin`/`SelectWorkspace`) en `SyncWorker` y `DesktopRootView`

**Status:** Done

**Description:** Actualizar `crates/magatzem-desktop` (`app_service.rs`, `sync_worker.rs`, `shell.rs`, `main.rs`): añadir `oidc_client_id: Option<String>` (`MAGATZEM_OIDC_CLIENT_ID`), `oidc_redirect_uri: Option<String>` (`MAGATZEM_OIDC_REDIRECT_URI`) y `preferred_workspace_id: Option<Uuid>` (`MAGATZEM_WORKSPACE_ID`) a `DesktopSyncConfig`; sustituir `SyncWorkerCommand::Login` por `StartAuthentikLogin`, `CancelAuthentikLogin` y `SelectWorkspace(Uuid)`; ejecutar el flujo OIDC PKCE loopback fuera del hilo UI enviando `SyncUiEvent::OpenAuthUrl { authorize_url }` y `WorkspaceSelectionRequired { workspaces }`; y abrir `authorize_url` en `DesktopRootView` mediante `cx.open_url` (inyectable en pruebas). Traducir de forma clara cualquier `404` en `/v1/sync/conflicts/{id}/resolve` a mensaje accionable en español en «Por revisar».

**Acceptance criteria:**
- [x] `DesktopSyncConfig::from_env` valida opcionalmente `MAGATZEM_OIDC_CLIENT_ID`, `MAGATZEM_OIDC_REDIRECT_URI` (exigiendo loopback `http://127.0.0.1` o `localhost`) y `MAGATZEM_WORKSPACE_ID` (UUID válido).
- [x] Pulsar «Iniciar sesión con Authentik» dispara `StartAuthentikLogin` fuera del hilo UI, abre el navegador con `cx.open_url` (o callback mock en tests) y completa el bootstrap tras recibir el callback loopback, sin congelar GPUI.
- [x] Cancelar el flujo en curso o cerrar la ventana detiene de inmediato el listener loopback sin bloqueos ni fugas de hilos.

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-desktop --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

**Dependencies:** T08

**Files likely touched:**
- `crates/magatzem-desktop/src/lib.rs`
- `crates/magatzem-desktop/src/app_service.rs`
- `crates/magatzem-desktop/src/sync_worker.rs`
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-desktop/src/main.rs`

**Estimated scope:** M

---

## T10: Suite E2E mock Authentik OIDC + API Fase 1, verificación `cargo test`/`clippy`/`cargo tree` y auditoría final `Standards`/`Spec`

**Status:** Done

**Description:** Actualizar y ampliar `crates/magatzem-desktop/tests/desktop_sync_tests.rs` (y pruebas de integración restantes) con un servidor mock fiel en proceso que combine Authentik OIDC (`/application/o/authorize/`, `/.well-known/openid-configuration`, `/application/o/token/`) y `magatzem-api` Fase 1 (`GET /v1/auth/config`, `GET /v1/auth/me`, `GET /v1/workspaces/current` exigiendo `X-Workspace-Id`, `GET /v1/sync/snapshot` con `generatedAt`, `GET /v1/sync/changes` con `nextCursor`, `POST /v1/sync/operations` con `message`, `404` en `/v1/auth/login` y `/v1/sync/conflicts/{id}/resolve`, y refresh OIDC contra Authentik). Ejecutar verificación completa bajo MSVC, validar `cargo tree` y pasar auditoría en dos ejes (`Standards` y `Spec` con `code-review`).

**Acceptance criteria:**
- [x] Las pruebas E2E *headless* `#[gpui::test]` cubren el circuito completo desde inicio de sesión PKCE en navegador simulado hasta sincronización silenciosa, conflicto con `message`, aviso claro ante `404` en `/resolve` y refresco contra Authentik.
- [x] Toda la suite `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan con 0 fallos y 0 advertencias bajo MSVC BuildTools.
- [x] `cargo tree -d` y `cargo tree -p magatzem-core` confirman versiones exactas fijadas, ausencia de `aws-lc-rs` y pureza total de `magatzem-core`.
- [x] `git status` en `D:\Github\magatzem-api` sigue limpio (cero cambios en el repo backend).

**Verification:**
- [x] Focused tests: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test -p magatzem-desktop desktop_sync_tests --locked'`
- [x] Build or broader check: `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`
- [x] Manual check: Verificar `cargo tree -d` y `cargo tree -p magatzem-core`, además de auditoría `Standards` + `Spec`.

**Dependencies:** T09

**Files likely touched:**
- `crates/magatzem-desktop/tests/desktop_sync_tests.rs`
- `crates/magatzem-desktop/tests/desktop_flow_tests.rs`

**Estimated scope:** M

---

## C04: Después de T08–T10 (Alineación completa verificada)
- [x] Pruebas *headless* `#[gpui::test]` e integración E2E cubren el flujo goauthentik OIDC PKCE + contratos reales de `magatzem-api` Fase 1
- [x] `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo tree -d` y `cargo tree -p magatzem-core` pasan sin advertencias
- [x] Auditoría final en dos ejes (`Standards` y `Spec`) realizada, corregida y reverificada
- [x] Revisión final y aprobación del usuario para cerrar `P-20261218-02-api-authentik-alignment`
