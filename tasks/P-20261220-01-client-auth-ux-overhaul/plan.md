# P-20261220-01-client-auth-ux-overhaul: Input Nativo GPUI, Login Nativo y Remediación Integral UX/Stock (`F01`–`F31`)

**Status:** Approved (2026-12-20)
**Created:** 2026-12-20
**Updated:** 2026-12-21
**Task list:** [todo.md](todo.md)
**Diagnóstico:** [diagnostico-20261220.md](../diagnostico-20261220.md)
**Plan backend paralelo:** [P-20261220-01-api-auth-catalog-fixes/plan.md](../../../magatzem-api/tasks/P-20261220-01-api-auth-catalog-fixes/plan.md)

## Overview
Corregir en el cliente Rust/GPUI (`magatzem`) todos los bugs críticos, defectos de entrada de texto y problemas de flujo/UX reportados en `F01`–`F31` (más los bugs detectados en el diagnóstico), organizados en 5 fases incrementales:
1. **Fundación GPUI:** componente `TextInput` con `EntityInputHandler` (caret parpadeante, selección/copiar/pegar, tildes/IME, flechas), modales globales cubriendo el sidebar, sistema de toasts flotantes, combobox buscable y componente de paginación reutilizable.
2. **Contratos, SQLite y Login Nativo:** vendoring de `contracts/api-v1/`, migración SQLite `0005`, cliente de `/v1/auth/{login,refresh,logout}` con manejo de `event: revoked` en SSE, y pantalla de login integrada sin navegador externo.
3. **Caducables, Traslados, Ficha e Incidencias:** acción explícita `+ Lote` en Tablero y modal *in-place* en Conteo Rápido, corrección de la carrera/estado en Traslados (`F30`) + rediseño del modal, enriquecimiento de `Resumen técnico`, resolución de discrepancias de `restock_receive`, alineación RBAC (`inventory_manage`) y modal de nota de resolución.
4. **Catálogo Wizard, Categorías y Ubicaciones Jerárquicas:** CRUD de categorías, wizard de altura estable para `Nuevo artículo` (SKU automático, código de barras opcional/autogenerable/escaneable sin submit por `Enter`, copy claro en `Nivel par` y `Factor base`) y jerarquía `Almacén -> Pasillo -> Estante -> Nivel -> Posición` con código `P03-E06-N03`.
5. **Reposición, Recepción, Paginación Global, Analítica y Administración:** flujo manual/completo de Reposición, vista propia e historial en Recepción, paginación (20 por defecto, configurable) en las 17 tablas, limpieza de Analítica y menú `•••` en Administración.

## Source of Truth
- [investigacion-inicial.md](../../docs/investigacion-inicial.md), [architecture.md](../../docs/architecture.md), [database-schema.md](../../docs/database-schema.md), [api-v1.md](../../docs/api-v1.md)
- [diagnostico-20261220.md](../diagnostico-20261220.md) y [backlog-bugs-ux.md](../backlog-bugs-ux.md)
- Código actual: `crates/magatzem-core`, `crates/magatzem-storage`, `crates/magatzem-sync`, `crates/magatzem-ui`, `crates/magatzem-desktop`

## Architecture Checks (`tasks/README.md`)
- **Dueños por crate:**
  - `magatzem-core`: helpers puros de SKU/código jerárquico `P03-E06-N03`, DTOs `contracts/api-v1/` y reglas de dominio (`LocationType::Level`, `LocationType::Position`).
  - `magatzem-storage`: migración `0005`, `categories_view`, `locations_view` ampliada, `incidents_view.resolution_note`, `restock_receive` con UUID determinístico de discrepancia y resolución sobre `restock_receive`.
  - `magatzem-sync`: cliente `/v1/auth/{login,refresh,logout}`, manejo de `event: revoked` en SSE, `KeyringSessionStore` con chunking y sync de categorías.
  - `magatzem-ui`: `TextInput` (`EntityInputHandler`), capa modal en raíz, toasts globales, `SearchableCombobox`, `TablePagination`, vistas actualizadas.
  - `magatzem-desktop`: `DesktopRootView` (capa modal/toast global, barrera `pending_adjustments` → `ItemDetail`), `DesktopAppService` (mapeo `parent_id`, categorías, login).
- **Garantías offline y SQLite:**
  - Todas las escrituras continúan bajo `WAL`, `foreign_keys = ON` y transacciones `BEGIN IMMEDIATE` en `magatzem-storage`; nunca se mutan `*_view` desde acciones UI (todo pasa por `local_intents` + `sync_outbox`).
  - Las categorías, ubicaciones jerárquicas, lotes, traslados, recepciones y resoluciones de incidencias funcionan offline y sobreviven reinicios.
- **Límite de dos repos y contratos:**
  - El cliente nunca conecta a PostgreSQL ni a Garage S3 directamente.
  - Phase 1 (`T01`–`T04`) no depende de cambios del backend y puede ejecutarse en paralelo.
  - Phase 2+ (`T05` en adelante) consume `contracts/api-v1/` exportados por `magatzem-api/tasks/P-20261220-01-api-auth-catalog-fixes/T08`.
- **Checks enfocados:**
  - Offline: resolución de incidencias autogeneradas en `restock_receive`, traslado con saldo `1` inmediato tras `+1`, creación de ubicaciones jerárquicas offline con `depends_on`.
  - Conflictos / errores: manejo de `401`/refresh sin borrado prematuro, `409 INSUFFICIENT_STOCK` y permisos `Owner` bloqueados en UI.
  - Fuera de plan: pruebas con lector HID/RFID físico real o instancia productiva de Authentik (cubiertas por tests unitarios/simulados).

## Dependency Order
```text
Phase 1 (GPUI Base, independiente del backend):
  T01 -> T02 -> T03 -> T04 -> C01

Phase 2 (Contratos + Auth Nativa, depende de backend T08):
  [Backend T08] -> T05 -> T06 -> T07 -> C02

Phase 3 (Caducables, Traslados, Ficha, Incidencias):
  (C01 + T05) -> T08, T09, T10, T11 -> C03

Phase 4 (Categorías, Wizard Artículo, Ubicaciones):
  (C01 + T05) -> T12 -> T13, T14 -> C04

Phase 5 (Reposición, Recepción, Paginación, Analítica, Admin):
  (C03 + C04) -> T15 -> T16 -> C05
```

## Task List

### Phase 1: Fundación GPUI (`F04`, `F06`, `F07`, `F10`, `F11`, `F12`, `F16`, `F22`, `F28`)
- [x] T01: Componente `TextInput` con `EntityInputHandler` (caret parpadeante, flechas, selección, IME/tildes, máscara contraseña)
- [x] T02: Migrar las 8 vistas a `TextInput` (eliminando `handle_key_down` duplicados) y añadir texto seleccionable en fichas/tablas
- [x] T03: Capa global de Modales cubriendo sidebar (`F04`) y sistema global de Toasts flotantes (`F16`, `F28`)
- [x] T04: Componentes reutilizables `SearchableCombobox` (`F10`) y `TablePagination` (`F22`)
- [x] C01: Checkpoint Phase 1 (`cargo test --workspace --locked`, `cargo clippy --workspace --all-targets`)

### Phase 2: Contratos, SQLite y Login Nativo (`F01`, `F02`)
- [x] T05: Vendoring `contracts/api-v1/`, migración SQLite `0005` (`categories_view`, `level`/`position`, `resolution_note`) y projector
- [x] T06: Cliente `magatzem-sync` para `/v1/auth/{login,refresh,logout}`, `event: revoked` en SSE y limpieza de keyring segura
- [x] T07: Pantalla de Login nativo integrada en `magatzem-desktop` / `magatzem-ui` sin navegador externo
- [x] C02: Checkpoint Phase 2 (`cargo test -p magatzem-storage -p magatzem-sync -p magatzem-ui --locked`) — *verificado en pruebas automatizadas; pendiente revisión del usuario*

### Phase 3: Caducables, Traslados, Ficha e Incidencias (`F03`, `F13`, `F18`, `F20`, `F29`, `F30`, `F31`)
- [x] T08: Acción `+ Lote` en Tablero para caducables (`F03`) y modal de lote *in-place* en Conteo Rápido (`F18`)
- [x] T09: Corrección de carrera/origen en Traslados (`F30`) y rediseño del modal `"Trasladar existencias"` (`F29`)
- [x] T10: Rediseño de `"Resumen técnico"` con grilla fluida, miniatura real y metadatos completos (`F31`)
- [x] T11: Resolución de discrepancias locales (`F20`), alineación RBAC `inventory_manage` y modal de nota de resolución (`F13`)
- [x] C03: Checkpoint Phase 3 (`cargo test --workspace --locked`, `cargo clippy --workspace --all-targets -- -D warnings`) — *aprobado por el usuario*

### Phase 4: Catálogo Wizard, Categorías y Ubicaciones Jerárquicas (`F05`, `F08`, `F17`, `F23`–`F27`)
- [x] T12: Gestión de categorías configurables (listar, crear, renombrar) y `SearchableCombobox` en formulario (`F23`)
- [x] T13: Wizard de altura estable para `"Nuevo artículo"` (`F05`, `F17`), SKU/barcode (`F25`, `F26`, fix `Enter` HID) y copy claro (`F24`, `F27`)
- [x] T14: Ubicaciones jerárquicas (`Almacén -> Pasillo -> Estante -> Nivel -> Posición`), `parent_id` y código `P03-E06-N03` (`F08`)
- [x] C04: Checkpoint Phase 4 (`cargo test --workspace --locked`, `cargo clippy --workspace --all-targets -- -D warnings`) — *aprobado por el usuario*

### Phase 5: Reposición, Recepción, Paginación Global, Analítica y Administración (`F09`, `F14`, `F15`, `F19`, `F21`, `F22`)
- [x] T15: Rediseño de Reposición (`F09`) y Recepción con bandeja/historial propio y contador real (`F19`, `F21`)
- [x] T16: Paginación global (20 por defecto, configurable) en las 20 tablas/listas (`F22`), Analítica limpia (`F14`) y menú `•••` en Admin (`F15`)
- [x] C05: Checkpoint Final Cliente (`cargo test --workspace --locked`: 218 passed, 0 failed, 0 ignored; `cargo clippy --workspace --all-targets -- -D warnings` limpio) — *pendiente revisión del usuario*

## Risks and Mitigations
| Risk | Impact | Mitigation |
|---|---|---|
| APIs pre-1.0 de `gpui = "=0.3.0"` en `EntityInputHandler` / IME Windows | High | Verificar firma exacta de `EntityInputHandler` en `gpui-0.3.0` y probar tildes (`áéíóúñ`) en Windows antes de migrar las 8 vistas |
| Migración de 8 vistas a `TextInput` y modal/toast global | Medium | Hacer la migración en `T02`/`T03` sin cambiar reglas de negocio en la misma tarea |
| Desfase temporal si Phase 2 inicia antes de `T08` en `magatzem-api` | Medium | Ejecutar Phase 1 (`T01`–`T04`) primero de forma independiente y desbloquear `T05` al exportar `contracts/api-v1/` |

## Open Questions (Resueltas)
1. **`F03` + `F18`:** En Tablero y Conteo Rápido para artículos caducables (`expirable_consumable`), reemplazar el `+1` por `+ Lote` *in-place* (consistente para todos los elementos): **Confirmado**.
2. **`F14` (Costos en Wizard):** Incluir sección/paso opcional de costos en el nuevo wizard de artículo (`T13`) y persistirlos en `DesktopAppService`/`Storage`: **Confirmado**.
3. **`F13` y `F22`:** Nota de resolución (`resolution_note`) **opcional**; preferencia de tamaño de página (`20`, `50`, `100`) persistida en `local_meta` de SQLite: **Confirmado**.
