# P-20261218-02-api-authentik-alignment: Alineación de Contratos API v1 y Flujo OIDC PKCE con goauthentik

**Status:** Completed
**Created:** 2026-12-18
**Updated:** 2026-12-18
**Task list:** [todo.md](todo.md)
**Plan previo relacionado:** [P-20261218-01-sync-auth-garage](../P-20261218-01-sync-auth-garage/plan.md) (`Completed`, línea base `102/102` pruebas y `0` advertencias en `clippy -D warnings`)

## Overview

Alinear íntegramente el cliente `magatzem` en `D:\Github\magatzem` con la implementación actual de fase 1 de `magatzem-api` en `D:\Github\magatzem-api` —incluyendo sus 4 artefactos autoritativos recién exportados en `contracts/api-v1/` y el nuevo flujo de autenticación delegado a **goauthentik OIDC (Authorization Code + PKCE S256)**— manteniendo de forma estricta la frontera de dos repositorios (**sin monorepo**).

### Matriz verificada de desfases (`magatzem-api` vs. `magatzem`)

La auditoría en solo lectura sobre `D:\Github\magatzem-api` (contratos exportados, handlers HTTP Go y documentación) confirmó exactamente **10 desfases**:

1. **Autenticación migrada a goauthentik OIDC (ruptura de contrato):** `POST /v1/auth/login` y `POST /v1/auth/refresh` fueron eliminados en `magatzem-api`. Se reemplazan por `GET /v1/auth/config` (`{ provider: "authentik", issuerUrl, audience }`), el **Flujo goauthentik OIDC Authorization Code + PKCE (`S256`)** vía `{issuerUrl}/.well-known/openid-configuration`, rotación/refresco contra el `token_endpoint` de Authentik y `GET /v1/auth/me` (aprovisionamiento JIT y listado `workspaces[]` sin cabecera `X-Workspace-Id`).
2. **`GET /v1/workspaces/current` exige `X-Workspace-Id` (ruptura de contrato):** el middleware `WorkspaceRBAC` devuelve `400 VALIDATION_ERROR` si se omite `X-Workspace-Id`. El bootstrap inicial sobre base vacía debe llamar primero a `GET /v1/auth/me` para descubrir y seleccionar el `workspace_id`, y solo después invocar `GET /v1/workspaces/current` con `X-Workspace-Id`.
3. **`SyncSnapshot` usa `generatedAt`:** la API serializa `generatedAt` (RFC 3339 UTC), mientras `SyncSnapshotResponse` esperaba `snapshotAt`.
4. **`SyncChangesResult` separa `cursor` y `nextCursor`:** la API devuelve `cursor` (el cursor solicitado) y `nextCursor` (el cursor avanzado tras la página). El cliente debe leer `nextCursor` y avanzar el estado local hasta `nextCursor` en `SyncEngine`.
5. **`SyncOperationReceipt` usa `message` (+ `details` opcional):** la API emite `message` y opcionalmente `details` en lugar de `errorMessage`.
6. **`Location.mapX` / `mapY` serializan como `DecimalCoord` (`string`):** la API envía coordenadas decimales exactas en texto (ej. `"12.50"`), no números JSON `f64`. `LocationDto` debe deserializar texto/opcional y `mapper.rs` validarlo y convertirlo a `f64` finito para `LocationProjection`.
7. **`WorkspaceContext.role` añade `"integration"`:** el enum es `owner | member | integration`. Requiere `WorkspaceRole::Integration` en `magatzem-core` y migración SQLite `0003_workspace_role_integration.sql` para ampliar el `CHECK` de `workspace_context_view.role`.
8. **`ErrorCode` añade `INTERNAL_ERROR` (`500`):** añadir `ApiErrorCode::InternalError` evita fallos de deserialización en `ApiErrorEnvelope` y conserva `message` y `requestId` en respuestas `5xx`.
9. **Artefactos `contracts/api-v1/` disponibles para vendoring:** `magatzem-api` ya exportó `openapi.json`, `schemas.json`, `error-codes.json` y `sync-operations.json`; deben copiarse tal cual a `D:\Github\magatzem\contracts\api-v1\`, actualizar `docs/api-v1.md` y `docs/database-schema.md`, y endurecer `contract_check.rs` contra los 4 JSON reales.
10. **Alcance Fase 1 vs. Fase 2 de `magatzem-api`:** `/v1/sync/stream`, `/v1/media/*` y `ResolveEscalatedSyncConflict` (`implementedInPhase: 2`) aún no están montados en Fase 1. El cliente conserva el fallback silencioso de SSE ante `404`, mantiene listo `GarageMediaClient` y muestra un aviso claro en español si `/v1/sync/conflicts/{id}/resolve` responde `404`, preservando íntegramente **«Descartar local»** y **«Reintentar tras actualizar»**.

### Alcance incluido vs. excluido

- **Incluido:** `contracts/api-v1/`, `docs/{api-v1.md,database-schema.md}`, crates `magatzem-core`, `magatzem-storage` (migración `0003`), `magatzem-sync` (`contract_check`, `contracts`, `error`, `session_store`, `auth`, `oidc`, `http_client`, `mapper`, `engine`, `reconcile`), `magatzem-ui` (panel de flujo goauthentik OIDC + selector de workspace + aviso Fase 1 en «Por revisar») y `magatzem-desktop` (`DesktopSyncConfig`, `SyncWorker`, `DesktopRootView` con `cx.open_url` y pruebas E2E mock de Authentik OIDC + API Fase 1).
- **Excluido:**
  - Cualquier edición dentro de `D:\Github\magatzem-api` (referencia estrictamente de solo lectura).
  - Conexión directa del cliente a PostgreSQL o almacenamiento de credenciales S3 de Garage.
  - Implementación de `magatzem-mobile` (`gpui-mobile`, Android/iOS).
  - Operaciones `git commit` o `git push` sin autorización explícita del usuario.

## Source of Truth

### Documentación y contratos de referencia
- Guía e invariantes del cliente: [AGENTS.md](../../AGENTS.md)
- Reglas de planificación: [tasks/README.md](../README.md)
- Contratos autoritativos en API (solo lectura): `D:\Github\magatzem-api\contracts\api-v1\{openapi.json,schemas.json,error-codes.json,sync-operations.json}`
- Copia *vendored* en cliente: [contracts/api-v1/README.md](../../contracts/api-v1/README.md)
- Contrato REST v1 y esquema DB del cliente: [docs/api-v1.md](../../docs/api-v1.md), [docs/database-schema.md](../../docs/database-schema.md), [docs/architecture.md](../../docs/architecture.md)

### Especificaciones OIDC y dependencias fijadas verificadas (`docs-first-framework-code`)
No se introducen *crates* externos nuevos; se conservan las versiones exactas ya fijadas en `Cargo.toml` y `Cargo.lock` (añadiendo únicamente la feature `v4` de `uuid = "=1.29.3"` en `magatzem-sync`, sin tocar `magatzem-core`):
- **OAuth 2.0 for Native Apps (RFC 8252 — loopback `127.0.0.1` + navegador del sistema):** https://datatracker.ietf.org/doc/html/rfc8252
- **Proof Key for Code Exchange by OAuth Public Clients (RFC 7636 — PKCE `S256`):** https://datatracker.ietf.org/doc/html/rfc7636
- **OpenID Connect Discovery 1.0:** https://openid.net/specs/openid-connect-discovery-1_0.html
- **`ureq = "=3.6.0"` (`NativeTls`, `http_status_as_error(false)`, `RequestBuilder::send_form`):**
  - https://docs.rs/ureq/3.6.0/ureq/struct.RequestBuilder.html#method.send_form
  - https://docs.rs/ureq/3.6.0/ureq/tls/enum.TlsProvider.html#variant.NativeTls
- **`gpui = "=0.3.0"` (`App::open_url`):** https://docs.rs/gpui/0.3.0/gpui/struct.App.html#method.open_url
- **`rusqlite = "=0.44.0"` (`TransactionBehavior::Immediate`):** https://docs.rs/rusqlite/0.44.0/rusqlite/enum.TransactionBehavior.html
- **`keyring = "=3.6.3"`:** https://docs.rs/keyring/3.6.3/keyring/struct.Entry.html
- **`sha2 = "=0.11.3"`:** https://docs.rs/sha2/0.11.3/sha2/
- **Comando verificado de compilación, pruebas y lint bajo MSVC BuildTools (`CARGO_HOME=D:\.cargo` en PowerShell 5.1):**
  `cmd /c 'set "CARGO_HOME=D:\.cargo"&& set "PATH=D:\.cargo\bin;%PATH%"&& cd /d D:\Github\magatzem && call "C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat" >nul && cargo test --workspace --locked && cargo clippy --workspace --all-targets -- -D warnings'`

## Architecture Decisions

### 1. Propiedad por Crate, Tablas SQLite e Invariantes
- **`magatzem-core`:** permanece 100% puro (sin GPUI, SQLite, red, `getrandom`, `chrono/clock` ni `windows-link`). Añade únicamente `WorkspaceRole::Integration` y `ApiErrorCode::InternalError`.
- **`magatzem-storage`:** añade la migración `0003_workspace_role_integration.sql` para recrear `workspace_context_view` dentro de `BEGIN IMMEDIATE` ampliando `CHECK (role IN ('owner', 'member', 'integration'))`. Garantiza que `WorkspaceRole::Integration` no sea tratado como `Owner`. Sigue sin almacenar secretos OIDC en SQLite.
- **`magatzem-sync`:** dueño del contrato wire (`contracts.rs`), verificador real sobre los 4 JSON de `contracts/api-v1/` (`contract_check.rs`), flujo goauthentik OIDC (`oidc.rs`), refresco *single-flight* contra `token_endpoint` (`auth.rs`), bootstrap por `GET /v1/auth/me` y `X-Workspace-Id` obligatorio en `/v1/workspaces/current` (`http_client.rs`, `engine.rs`), y corrección de DTOs (`SyncSnapshotResponse.generated_at`, `SyncChangesResponse.next_cursor`, `SyncOperationReceipt.message` + `details`, `LocationDto.map_x/map_y` como `DecimalCoord`).
- **`magatzem-ui`:** mantiene prohibidas `gpui_platform`, `rusqlite`, `ureq`, `magatzem-storage`, `magatzem-sync` y `smol`. Reemplaza los campos de email/contraseña (`LoginCredentials`/`LoginEmail`/`LoginPassword`) por un panel limpio de **Flujo goauthentik** (`«Iniciar sesión con Authentik»`, estado de espera con «Cancelar» y selector compacto de workspace cuando `/v1/auth/me` devuelva varios workspaces activos), cumpliendo `laws-of-ux` (texto + ícono, sin contraseñas en la app). En `review_panel.rs`, conserva «Descartar local» y «Reintentar tras actualizar», y presenta aviso claro en español si `/resolve` devuelve `404` en API Fase 1.
- **`magatzem-desktop`:** añade `MAGATZEM_OIDC_CLIENT_ID`, `MAGATZEM_OIDC_REDIRECT_URI` y `MAGATZEM_WORKSPACE_ID` opcionales a `DesktopSyncConfig`; reemplaza `SyncWorkerCommand::Login` por `StartAuthentikLogin`, `CancelAuthentikLogin` y `SelectWorkspace(Uuid)`; emite `SyncUiEvent::OpenAuthUrl { authorize_url }` y `WorkspaceSelectionRequired { workspaces }`; y abre el navegador con `cx.open_url(&authorize_url)` en `DesktopRootView` (inyectable en pruebas *headless* `#[gpui::test]` para no abrir navegador real).

### 2. Flujo goauthentik OIDC (RFC 8252 + RFC 7636 PKCE `S256`) y Refresh Single-Flight
1. Al pulsar **«Iniciar sesión con Authentik»**, `SyncWorker` ejecuta `GET /v1/auth/config` → `{ provider: "authentik", issuerUrl, audience }`.
2. Valida `issuerUrl` (`https://` o loopback `http://127.0.0.1` / `localhost`), consulta `{issuerUrl}/.well-known/openid-configuration` y valida `authorization_endpoint` y `token_endpoint`.
3. Abre un listener HTTP loopback efímero `127.0.0.1:0` (RFC 8252) —o la URI loopback configurada en `MAGATZEM_OIDC_REDIRECT_URI`—, genera `code_verifier` + `state` CSPRNG con PKCE `S256` (`sha2` + base64url sin dependencias externas nuevas), y construye la URL de autorización con `client_id` (`MAGATZEM_OIDC_CLIENT_ID` o fallback `audience`), scopes `openid profile email offline_access` y `redirect_uri`.
4. Emite `SyncUiEvent::OpenAuthUrl { authorize_url }` para que GPUI invoque `cx.open_url` en el hilo principal mientras el worker espera cooperativamente (`StopSignal` + timeout) el callback loopback.
5. Al recibir `code` y verificar `state`, intercambia el código vía `POST token_endpoint` (`ureq 3.6.0` `send_form`) por `access_token` + `refresh_token` opcional + `expires_in`, guarda `StoredSession` en `KeyringSessionStore` (`token_endpoint`, `client_id`, `issuer_url`, `user_email`, `user_full_name` con redacción de tokens en `Debug`), consulta `GET /v1/auth/me` y completa el bootstrap.
6. Cuando el token expira o la API responde `401`, `AuthManager` refresca en *single-flight* contra el `token_endpoint` persistido de Authentik usando `refresh_token` y `client_id` (limpiando la sesión ante error definitivo `invalid_grant` / `400` / `401`, y soportando tokens sin `refresh_token` como `mgz_it_*` devolviendo `SessionExpired`).

### 3. Bootstrap de Workspace con `GET /v1/auth/me` y Guarda `WorkspaceMismatch`
- Si SQLite ya tiene `workspace_id` fijado (`workspace_context_view` / `sync_outbox`), toda sincronización respeta la guarda `WorkspaceMismatch` y nunca cambia automáticamente a otro workspace.
- Si SQLite está vacío (`workspace_id == None`):
  - Si `MAGATZEM_WORKSPACE_ID` coincide con un workspace activo en `GET /v1/auth/me`, o si el usuario tiene exactamente 1 workspace activo, se selecciona y persiste automáticamente y el ciclo continúa con `GET /v1/workspaces/current` + `X-Workspace-Id`.
  - Si hay más de 1 workspace activo sin selección previa, `SyncEngine` devuelve `SyncError::WorkspaceSelectionRequired { workspaces }` y la UI muestra el selector compacto para que el operador elija antes de descargar el snapshot.
  - Si tiene `0` workspaces activos, muestra mensaje claro en español sin ciclo infinito.

### 4. Contratos a Congelar Primero y Alcance de Verificaciones
- **Orden estricto por checkpoints:**
  1. `C01` (`T01`–`T02`): vendoring de `contracts/api-v1/` + docs + `contract_check.rs`.
  2. `C02` (`T03`–`T04`): `magatzem-core` + migración SQLite `0003` + corrección de DTOs wire/Sync (`generatedAt`, `nextCursor`, `message`/`details`, `DecimalCoord`).
  3. `C03` (`T05`–`T07`): contratos auth/OIDC + `oidc.rs` (PKCE S256 loopback + discovery + `token_endpoint`) + `AuthManager` + bootstrap `/v1/auth/me` y `X-Workspace-Id`.
  4. `C04` (`T08`–`T10`): panel goauthentik en `magatzem-ui` + aviso `404` en `/resolve` + `SyncWorker` / `DesktopRootView` + E2E mock Authentik OIDC + API Fase 1 + auditoría `Standards`/`Spec`.
- **Verificaciones fuera de este plan:** despliegue en vivo de Authentik/PostgreSQL/Garage y hardware móvil (`magatzem-mobile`).

## Dependency Order

```text
T01 (Vendor contracts/api-v1/ + alinear docs/api-v1.md y docs/database-schema.md)
 └──> T02 (Endurecer contract_check.rs contra los 4 JSON autoritativos)
       └──[C01]
             ├──> T03 (magatzem-core: Integration + InternalError; storage: migración 0003)
             │     └──> T04 (DTOs sync: generatedAt, nextCursor, message, DecimalCoord, 5xx)
             │           └──[C02]
             │                 ├──> T05 (Contratos OIDC/Auth + StoredSession con metadata OIDC)
             │                 │     └──> T06 (oidc.rs: Discovery + PKCE S256 loopback + AuthManager refresh)
             │                 │           └──> T07 (ApiHttpClient auth/config + auth/me + bootstrap SyncEngine)
             │                 │                 └──[C03]
             │                 │                       ├──> T08 (magatzem-ui: panel goauthentik + picker + 404 /resolve)
             │                 │                       └──> T09 (magatzem-desktop: SyncWorker + DesktopRootView open_url)
             │                 │                             └──> T10 (E2E mock Authentik+API Fase 1, MSVC test/clippy, code-review)
             │                 │                                   └──[C04]
```

## Task List

### Phase A: Contratos Vendored, Documentación y Verificador (`C01`)
- [x] T01: Copiar `contracts/api-v1/` desde `magatzem-api` y alinear `docs/{api-v1.md,database-schema.md}`
- [x] T02: Actualizar `contract_check.rs` para validar los 4 archivos reales de `contracts/api-v1/`

### C01: Después de T01–T02 (Contratos autoritativos vendoreados y validados)
- [x] `contracts/api-v1/{openapi.json,schemas.json,error-codes.json,sync-operations.json}` coinciden byte a byte con `D:\Github\magatzem-api\contracts\api-v1\` sin modificar `magatzem-api`
- [x] `contract_check` y `cargo test --workspace --locked` + `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Auditoría en dos ejes (`Standards` y `Spec`) realizada y aprobada por el usuario

### Phase B: Dominio Puro, Migración SQLite `0003` y DTOs Sync Fase 1 (`C02`)
- [x] T03: Añadir `WorkspaceRole::Integration`, `ApiErrorCode::InternalError` y migración SQLite `0003_workspace_role_integration.sql`
- [x] T04: Corregir DTOs de sync (`generatedAt`, `nextCursor`, `message`+`details`, `DecimalCoord`, `WorkspaceContext.status`) y avance de cursor

### C02: Después de T03–T04 (Esquema local y contrato wire Sync Fase 1 alineados)
- [x] `cargo tree -p magatzem-core` confirma 100% pureza; migración `0003` verificada de forma idempotente en disco/memoria
- [x] Pruebas unitarias y mock verifican deserialización de `generatedAt`, avance por `nextCursor`, `message` en recibos, `DecimalCoord` y `INTERNAL_ERROR`
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Auditoría en dos ejes (`Standards` y `Spec`) realizada y aprobada por el usuario

### Phase C: Flujo OIDC PKCE con goauthentik, Refresh y Bootstrap `/v1/auth/me` (`C03`)
- [x] T05: Definir contratos OIDC/Auth (`/v1/auth/config`, `/v1/auth/me`, Discovery, Token), retirar `login`/`refresh` obsoletos y ampliar `StoredSession`
- [x] T06: Implementar `oidc.rs` (Discovery, PKCE `S256` RFC 7636, loopback callback RFC 8252 con `StopSignal`, intercambio y refresh `send_form`) y adaptar `AuthManager`
- [x] T07: Implementar `fetch_auth_config`, `fetch_auth_me`, `current_workspace(workspace_id)` estricto y bootstrap multi-workspace en `SyncEngine`

### C03: Después de T05–T07 (Flujo OIDC PKCE y bootstrap `/v1/auth/me` verificados)
- [x] Pruebas contra mock OIDC Authentik verifican Discovery, PKCE `S256`, verificación de `state`, intercambio de código, refresh *single-flight* en `token_endpoint` y redacción de tokens en `Debug`
- [x] Pruebas verifican que `GET /v1/auth/me` omite `X-Workspace-Id`, `GET /v1/workspaces/current` lo exige y `WorkspaceMismatch` sigue protegiendo BD ya vinculada
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan bajo MSVC
- [x] Auditoría en dos ejes (`Standards` y `Spec`) realizada y aprobada por el usuario

### Phase D: UI goauthentik, `SyncWorker`, Manejo Fase 1 y E2E (`C04`)
- [x] T08: Actualizar `magatzem-ui` con panel de flujo goauthentik (sin contraseña), selector de workspace y aviso claro ante `404` en `/resolve`
- [x] T09: Cablear flujo goauthentik (`cx.open_url`, `StartAuthentikLogin`/`CancelAuthentikLogin`/`SelectWorkspace`) en `SyncWorker` y `DesktopRootView`
- [x] T10: Suite E2E mock Authentik OIDC + API Fase 1, verificación `cargo test`/`clippy`/`cargo tree` y auditoría final `Standards`/`Spec`

### C04: Después de T08–T10 (Alineación completa verificada)
- [x] Pruebas *headless* `#[gpui::test]` e integración E2E cubren el flujo completo: `GET /v1/auth/config` → Discovery → PKCE loopback → `GET /v1/auth/me` → `/v1/workspaces/current` (`X-Workspace-Id`) → snapshot `generatedAt` → changes `nextCursor` → conflicto `message` → aviso `404` `/resolve` → refresh contra Authentik
- [x] `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo tree -d` y `cargo tree -p magatzem-core` pasan sin errores ni advertencias
- [x] Auditoría final en dos ejes (`Standards` y `Spec`) realizada y aprobada por el usuario

## Risks and Mitigations

| Risk | Impact | Mitigation |
|---|---|---|
| Desfase silencioso si `magatzem-api` vuelve a cambiar rutas o esquemas | High | Vendorear los 4 JSON autoritativos en `contracts/api-v1/` y validar estructura real en `contract_check.rs` dentro de `cargo test` |
| Callback loopback PKCE bloquea el cierre de la app o acepta un `state` inválido/CSRF | High | Listener en `127.0.0.1` con timeout acotado y `StopSignal`, verificación estricta constante/exacta de `state`, respuesta HTML con `Cache-Control: no-store` |
| Refresco en paralelo o token expirado rompe rotación en Authentik o deja estado incoherente | High | Conservar bloqueo *single-flight* en `AuthManager` apuntando a `token_endpoint` + `client_id` de `StoredSession`; limpiar sesión si `token_endpoint` rechaza `refresh_token` |
| Usuario con múltiples workspaces cambia inadvertidamente de workspace sobre una BD con outbox pendiente | High | Mantener `WorkspaceMismatch` cuando exista `workspace_context_view` previo y exigir selección explícita en UI solo durante bootstrap vacío |
| Reabrir un navegador real durante `cargo test` / `#[gpui::test]` | Medium | Inyectar callback `open_url` en `DesktopRootView` (por defecto `cx.open_url`, mock en pruebas *headless*) |
| Usuario intenta conciliación escalada contra servidor Fase 1 sin `/v1/sync/conflicts/{id}/resolve` | Medium | Devolver error amigable en español ante `404` preservando «Descartar local» y «Reintentar tras actualizar» |
