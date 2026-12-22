# Task List: P-20261220-01-client-auth-ux-overhaul

**Plan:** [plan.md](plan.md)
**Updated:** 2026-12-21

## T01: Componente `TextInput` con `EntityInputHandler` (caret, flechas, selección, IME/tildes, contraseña)

**Status:** Done

**Description:** Crear un componente de entrada de texto con estado en `magatzem-ui` que implemente `gpui::EntityInputHandler` y `window.handle_input` sobre `gpui = "=0.3.0"`, soportando parpadeo del cursor (`F06`), navegación con flechas/Home/End (`F12`), composición nativa de tildes/dead keys en Windows (`F11`), selección de texto + `Ctrl+A/C/X/V` (`F07`) y modo enmascarado para contraseñas (`F02`).

**Acceptance criteria:**
- [ ] El cursor parpadea cuando el campo tiene foco y se mueve con flechas, `Home` y `End`.
- [ ] Escribir palabras con tilde (`Apareció`, `ñ`) compone el carácter único sin insertar comillas extra.
- [ ] Soporta selección con ratón/`Shift+Flechas`, copiar/cortar/pegar/`Ctrl+A` y enmascarado opcional.

**Verification:**
- [ ] Focused tests: `cargo test -p magatzem-ui --locked`
- [ ] Build or broader check: `cargo clippy -p magatzem-ui --all-targets`
- [ ] Manual check: Probar tildes, selección y flechas en un input de la app en Windows.

**Dependencies:** None

**Files likely touched:**
- `crates/magatzem-ui/src/components/input.rs`
- `crates/magatzem-ui/src/components/mod.rs`

**Estimated scope:** M

---

## T02: Migrar las 8 vistas a `TextInput` y habilitar texto seleccionable en fichas/tablas

**Status:** Done

**Description:** Reemplazar los buffers `String` planos y los 8 métodos duplicados `handle_key_down` en las vistas de `magatzem-ui` por entidades `TextInput`, y habilitar selección/copia en textos clave de lectura (SKU, códigos, notas, incidencias, `F07`).

**Acceptance criteria:**
- [ ] Las 8 vistas (`dashboard`, `catalog_view`, `item_detail`, `cycle_count_view`, `incidents_view`, `restock_view`, `receiving_view`, `workspace_admin_view`) usan `TextInput`.
- [ ] Todos los campos de la app permiten seleccionar, copiar, pegar (incluyendo `RestockView`) y usar tildes/flechas.
- [ ] Textos clave de solo lectura (SKU, códigos, notas) permiten selección o copia directa.

**Verification:**
- [ ] Focused tests: `cargo test -p magatzem-ui --locked`
- [ ] Build or broader check: `cargo clippy --workspace --all-targets`
- [ ] Manual check: Verificar escritura con tildes en Notas de incidencia y Catálogo.

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-ui/src/catalog_view.rs`
- `crates/magatzem-ui/src/incidents_view.rs`
- `crates/magatzem-ui/src/item_detail.rs`
- `crates/magatzem-ui/src/restock_view.rs`
- `crates/magatzem-ui/src/receiving_view.rs`

**Estimated scope:** M

---

## T03: Capa global de Modales cubriendo sidebar (`F04`) y sistema global de Toasts flotantes (`F16`, `F28`)

**Status:** Done

**Description:** Elevar el montaje de los modales activos al nivel raíz de `DesktopRootView` para que el scrim oscuro cubra también la barra lateral izquierda (`F04`), e implementar un sistema global de notificaciones **Toast** flotantes con autocierre y descarte manual, filtrando mensajes vacíos/blancos para eliminar los banners inline molestos y el banner rojo vacío (`F16`, `F28`, `F15`).

**Acceptance criteria:**
- [ ] Todos los modales (Catálogo, Incidencias, Ficha, Reposición) oscurecen y bloquean el 100% de la ventana incluyendo el sidebar.
- [ ] Los mensajes de éxito/error/aviso se muestran como toasts flotantes sin desplazar tablas ni tarjetas.
- [ ] Cadenas vacías o con solo espacios nunca renderizan toasts ni banners vacíos.

**Verification:**
- [ ] Focused tests: `cargo test -p magatzem-ui -p magatzem-desktop --locked`
- [ ] Build or broader check: `cargo clippy --workspace --all-targets`
- [ ] Manual check: Abrir "Nuevo artículo" y guardar un ítem verificando scrim completo y toast flotante.

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-ui/src/components/modal.rs`
- `crates/magatzem-ui/src/components/panel.rs`
- `crates/magatzem-ui/src/components/mod.rs`

**Estimated scope:** M

---

## T04: Componentes reutilizables `SearchableCombobox` (`F10`) y `TablePagination` (`F22`)

**Status:** Done

**Description:** Crear el componente `SearchableCombobox` (input buscable con menú desplegable filtrado en overlay, `F10`) y el componente `TablePagination` (paginador reutilizable con límite por defecto de **20 ítems por página** y selector configurable, `F22`).

**Acceptance criteria:**
- [ ] `SearchableCombobox` filtra opciones al escribir dentro de un dropdown sin renderizar muros de chips.
- [ ] `TablePagination` calcula rango visible, página actual/total y permite cambiar el tamaño de página (20 por defecto).
- [ ] Ambos componentes tienen pruebas unitarias de filtrado y cálculo de páginas.

**Verification:**
- [ ] Focused tests: `cargo test -p magatzem-ui --locked`
- [ ] Build or broader check: `cargo clippy -p magatzem-ui --all-targets`
- [ ] Manual check: Revisar estado vacío y desbordamiento del dropdown.

**Dependencies:** T01

**Files likely touched:**
- `crates/magatzem-ui/src/components/combobox.rs`
- `crates/magatzem-ui/src/components/pagination.rs`
- `crates/magatzem-ui/src/components/mod.rs`

**Estimated scope:** M

---

## C01: After T01-T04
- [ ] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets` pasan
- [ ] Comprobado manualmente: cursor parpadeante, flechas, selección, tildes (`Apareció`), scrim sobre sidebar y toasts
- [ ] User review is complete

---

## T05: Vendoring `contracts/api-v1/`, migración SQLite `0005` y projector

**Status:** Done

**Description:** Sincronizar `contracts/api-v1/` desde `magatzem-api` (incluyendo `/v1/auth/*`, `/v1/categories`, `level`/`position`, `discrepancyIncidentId`, `resolutionNote`), actualizar DTOs en `magatzem-core`/`magatzem-sync`, y crear la migración SQLite `0005_categories_locations_incidents.sql` junto con las actualizaciones en `projector.rs` y `queries.rs`.

**Acceptance criteria:**
- [ ] `contracts/api-v1/` coincide con `magatzem-api` y los tests de paridad de contratos en `magatzem-sync` pasan.
- [ ] La migración `0005` crea `categories_view`, amplía `locations_view` con `level`/`position` y agrega `resolution_note` a `incidents_view`.
- [ ] `projector` y `queries` proyectan y leen categorías, ubicaciones y notas de resolución bajo `BEGIN IMMEDIATE`.

**Verification:**
- [ ] Focused tests: `cargo test -p magatzem-core -p magatzem-storage -p magatzem-sync --locked`
- [ ] Build or broader check: `cargo clippy --workspace --all-targets`
- [ ] Manual check: Ejecutar tests de migración SQLite sobre base en memoria/archivo.

**Dependencies:** T04 (y `magatzem-api/P-20261220-01-api-auth-catalog-fixes/T08`)

**Files likely touched:**
- `contracts/api-v1/openapi.json`
- `crates/magatzem-core/src/types.rs`
- `crates/magatzem-storage/src/migrations/0005_categories_locations_incidents.sql`
- `crates/magatzem-storage/src/projector.rs`
- `crates/magatzem-sync/src/contracts.rs`

**Estimated scope:** M

---

## T06: Cliente `magatzem-sync` para `/v1/auth/{login,refresh,logout}`, `event: revoked` en SSE y limpieza segura

**Status:** Done

**Description:** Implementar en `magatzem-sync` las llamadas a `POST /v1/auth/login`, `POST /v1/auth/refresh` y `POST /v1/auth/logout`, consolidar el almacenamiento fragmentado en `KeyringSessionStore`, gestionar `event: revoked` en `sse.rs` para disparar refresco antes de marcar expiración, y registrar el motivo exacto de fallo de sesión en `sync_worker.rs` (`F01`, `F02`).

**Acceptance criteria:**
- [ ] `AuthManager` refresca proactiva y reactivamente contra `POST /v1/auth/refresh` sin borrar la sesión ante errores transitorios de red.
- [ ] `sse.rs` detecta `event: revoked` y dispara refresco de token antes de reconectar.
- [ ] `sync_worker.rs` registra la causa técnica real si ocurre `SessionExpired` sin exponer secretos.

**Verification:**
- [ ] Focused tests: `cargo test -p magatzem-sync --locked`
- [ ] Build or broader check: `cargo test -p magatzem-desktop --locked`
- [ ] Manual check: Simular expiración/401 en mock HTTP y verificar renovación transparente.

**Dependencies:** T05

**Files likely touched:**
- `crates/magatzem-sync/src/auth.rs`
- `crates/magatzem-sync/src/http_client.rs`
- `crates/magatzem-sync/src/session_store.rs`
- `crates/magatzem-sync/src/sse.rs`
- `crates/magatzem-desktop/src/sync_worker.rs`

**Estimated scope:** M

---

## T07: Pantalla de Login nativo integrada en `magatzem-desktop` / `magatzem-ui` sin navegador externo

**Status:** Done

**Description:** Crear la vista de inicio de sesión nativa dentro de la aplicación (usuario/correo + contraseña enmascarada con `TextInput`) conectada a `SyncWorkerCommand::LoginWithCredentials`, eliminando la apertura obligatoria del navegador externo para el flujo principal (`F02`).

**Acceptance criteria:**
- [ ] Al iniciar sin sesión válida o al expirar la sesión, la app ofrece el formulario nativo dentro de la propia ventana.
- [ ] El campo contraseña oculta los caracteres en pantalla y muestra mensajes claros de error si las credenciales fallan.
- [ ] Al autenticarse, se inicia la sincronización y SSE sin abrir navegador externo.

**Verification:**
- [ ] Focused tests: `cargo test -p magatzem-ui -p magatzem-desktop --locked`
- [ ] Build or broader check: `cargo clippy --workspace --all-targets`
- [ ] Manual check: Probar login/logout desde la ventana de escritorio.

**Dependencies:** T02, T03, T06

**Files likely touched:**
- `crates/magatzem-ui/src/dashboard.rs`
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-desktop/src/sync_worker.rs`

**Estimated scope:** M

---

## C02: After T05-T07
- [x] `cargo test -p magatzem-storage -p magatzem-sync -p magatzem-ui --locked` pasa
- [x] Login nativo y renovación automática de token verificados sin navegador externo
- [ ] User review is complete

---

## T08: Caducables en Tablero (`+ Lote`, `F03`) y modal de lote *in-place* en Conteo Rápido (`F18`)

**Status:** Done

**Description:** En Tablero (`DailyDashboardView`), reemplazar el botón engañoso `+1` de artículos `expirable_consumable` por una acción explícita `+ Lote` (o acceso directo al modal de lote) que no falle al pulsarla (`F03`); y en Conteo Rápido (`CycleCountView`), abrir el modal de ingreso de lote directamente sobre la misma ventana sin navegar a `AppSection::ItemDetail` (`F18`).

**Acceptance criteria:**
- [x] Ningún artículo `expirable_consumable` muestra un `+1` habilitado que falle con error al pulsarlo.
- [x] Pulsar `+ Lote` / `Ingresar lote` en Conteo Rápido abre el modal de lote en la misma vista y actualiza el conteo al guardar.
- [x] Si se navega a `ItemDetail` por otro flujo, `"Volver"` respeta la sección de origen.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui -p magatzem-desktop --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Ingresar un lote desde Conteo Rápido sin perder la pantalla de conteo.

**Dependencies:** T03, T05

**Files likely touched:**
- `crates/magatzem-ui/src/dashboard.rs`
- `crates/magatzem-ui/src/cycle_count_view.rs`
- `crates/magatzem-ui/src/components/button.rs`
- `crates/magatzem-desktop/src/shell.rs`

**Estimated scope:** M

---

## T09: Corrección de carrera/origen en Traslados (`F30`) y rediseño del modal `"Trasladar existencias"` (`F29`)

**Status:** Done

**Description:** Sincronizar `start_adjust_worker` con `item_detail` (barrera o refresco al completar `pending_adjustments`), recalcular el origen con saldo `> 0` al recargar o abrir el modal de traslado, eliminar el auto-swap silencioso hacia ubicaciones con `0`, deshabilitar `"Trasladar"` en filas con saldo `0`, validar `qty <= disponible` en UI con mensaje claro en español (`F30`), y rediseñar el modal usando `SearchableCombobox` (`F29`).

**Acceptance criteria:**
- [x] Trasladar inmediatamente después de un `+1` o cuando existe saldo `1` funciona sin error falso de saldo `0`.
- [x] El selector de origen solo permite ubicaciones con stock `> 0` y el destino excluye el origen seleccionado.
- [x] Los mensajes de error de saldo usan redacción clara en español (sin `"ajuste solicitado -1"`).

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui -p magatzem-desktop -p magatzem-storage --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Incrementar existencia a `1` y trasladar `1` unidad entre ubicaciones.

**Dependencies:** T03, T04, T05

**Files likely touched:**
- `crates/magatzem-ui/src/item_detail.rs`
- `crates/magatzem-desktop/src/shell.rs`
- `crates/magatzem-desktop/src/app_service.rs`

**Estimated scope:** M

---

## T10: Rediseño de `"Resumen técnico"` con grilla fluida, miniatura real y metadatos completos (`F31`)

**Status:** Done

**Description:** Rehacer `ItemDetailView::render_overview_panel` usando una grilla fluida equilibrada (eliminando el espacio vacío derecho), renderizando la miniatura real de la foto local cuando exista `photo_local_path`, quitando duplicados del encabezado y mostrando ubicación predeterminada, proveedor preferido y notas (`F31`).

**Acceptance criteria:**
- [x] Las celdas de `"Resumen técnico"` ocupan el ancho completo del panel sin media tarjeta vacía.
- [x] Cuando hay foto en caché local, se muestra la miniatura real en lugar de solo el icono de cámara.
- [x] Se muestran ubicación predeterminada, proveedor preferido y presentaciones/RFID de forma legible.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Abrir la ficha de un artículo con y sin fotografía asignada.

**Dependencies:** T02, T05

**Files likely touched:**
- `crates/magatzem-ui/src/item_detail.rs`
- `crates/magatzem-desktop/src/app_service.rs`

**Estimated scope:** S

---

## T11: Resolución de discrepancias locales (`F20`), alineación RBAC `inventory_manage` y nota de resolución (`F13`)

**Status:** Done

**Description:** Generar UUIDv7 determinístico en `restock_receive` y enviarlo como `discrepancyIncidentId` al backend, permitir que `Storage::enqueue_resolve_incident` resuelva/descarte discrepancias pendientes de `restock_receive` (eliminando el error `incidents_view`, `F20`), alinear el permiso UI/local a `inventory_manage` y abrir un modal solicitando nota de resolución al resolver/descartar (`F13`).

**Acceptance criteria:**
- [x] Las incidencias generadas por recepción a ciegas muestran notas en español y se pueden resolver/descartar tanto offline como tras sincronizar.
- [x] Al pulsar `Resolver` o `Descartar`, se solicita una nota de resolución y se conserva intacta la nota original de la incidencia.
- [x] Los botones de resolución respetan `can_manage()` (`inventory_manage`), alineado con `magatzem-api`.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-storage -p magatzem-ui --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Recibir con discrepancia y resolver la incidencia resultante con nota de cierre.

**Dependencies:** T03, T05

**Files likely touched:**
- `crates/magatzem-storage/src/ops_outbox.rs`
- `crates/magatzem-storage/src/queries.rs`
- `crates/magatzem-ui/src/incidents_view.rs`
- `crates/magatzem-desktop/src/app_service.rs`

**Estimated scope:** M

---

## C03: After T08-T11
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` pasan
- [ ] Probado: lote *in-place*, traslado con saldo `1`, `"Resumen técnico"` y resolución de incidencias de recepción con nota
- [x] User review is complete

---

## T12: Gestión de categorías configurables (crear/renombrar) y combobox de categoría (`F23`)

**Status:** Done

**Description:** Añadir lectura/creación/renombrado de categorías en `magatzem-storage` (`categories_view` + `local_intents` + `sync_outbox`) y exponer su gestión desde Catálogo junto con `SearchableCombobox` en los formularios de artículo (`F23`).

**Acceptance criteria:**
- [x] En `"Nuevo artículo"` / edición, `Categoría *` se elige desde la lista de categorías configuradas (no texto libre).
- [x] El usuario puede crear nuevas categorías y renombrar las existentes desde Catálogo, reflejándose offline y al sincronizar.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-storage -p magatzem-ui --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Crear y renombrar una categoría y usarla al crear un artículo.

**Dependencies:** T04, T05

**Files likely touched:**
- `crates/magatzem-storage/src/ops_outbox.rs`
- `crates/magatzem-storage/src/queries.rs`
- `crates/magatzem-ui/src/catalog_view.rs`
- `crates/magatzem-desktop/src/app_service.rs`

**Estimated scope:** M

---

## T13: Wizard de altura estable para `"Nuevo artículo"` (`F05`, `F17`), SKU/barcode (`F25`, `F26`) y copy claro (`F24`, `F27`)

**Status:** Done

**Description:** Rediseñar el modal `"Nuevo artículo"` como un **Wizard por pasos de dimensiones fijas** (Paso 1: Identidad y tipo; Paso 2: Stock, ubicación y categoría; Paso 3: Reglas específicas FEFO/Activo, Multi-UOM y foto) para eliminar el redimensionamiento y la sobrecarga visual (`F05`, `F17`). Autogenerar SKU (`F25`), hacer código de barras opcional/autogenerable/escaneable evitando que `Enter` del escáner HID envíe el formulario (`F26`), y añadir explicaciones claras en `"Nivel par"` (`F24`) y `"Factor base"` (`F27`).

**Acceptance criteria:**
- [x] El modal mantiene una altura estable al cambiar de paso o de tipo de artículo (`Consumible`, `Caducable`, `Activo`).
- [x] `SKU` se pre-genera automáticamente y `Código barras` es opcional con botón de autogeneración y soporte seguro para escáner HID (`Enter` no envía el form).
- [x] `"Nivel par"` y `"Factor base"` muestran ayuda clara (incluyendo equivalencia legible `1 Caja = 10 u.`), y al guardar se muestra un toast (`F28`).

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-core -p magatzem-ui --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Recorrer el wizard para los 3 tipos de artículo y probar `Enter` en el campo código de barras.

**Dependencies:** T03, T04, T12

**Files likely touched:**
- `crates/magatzem-core/src/types.rs`
- `crates/magatzem-ui/src/catalog_view.rs`
- `crates/magatzem-ui/src/components/modal.rs`

**Estimated scope:** M

---

## T14: Ubicaciones jerárquicas (`Almacén -> Pasillo -> Estante -> Nivel -> Posición`) y código `P03-E06-N03` (`F08`)

**Status:** Done

**Description:** Conectar `parent_id` en `CatalogLocationVm` y `DesktopAppService::save_catalog_location` (eliminando el `parent_id: None` fijo), añadir `Nivel` (`level`) y `Posición` (`position`), rediseñar el modal `"Nueva ubicación"` como selector guiado desde almacén hasta posición con vista previa de código autogenerado (`P03-E06-N03`) y mostrar la jerarquía en árbol en la pestaña de Ubicaciones (`F08`).

**Acceptance criteria:**
- [x] Se pueden crear ubicaciones anidadas (`Almacén -> Pasillo -> Estante -> Nivel -> Posición`) conservando `parent_id` tanto offline como online.
- [x] El código se autogenera de forma legible según la ruta jerárquica (`P03-E06-N03`) con opción de ajuste manual.
- [x] La pestaña de Ubicaciones muestra la jerarquía padre-hijo de forma clara.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-core -p magatzem-storage -p magatzem-ui --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Crear Almacén -> Pasillo 3 -> Estante 6 -> Nivel 3 y verificar código `P03-E06-N03`.

**Dependencies:** T04, T05

**Files likely touched:**
- `crates/magatzem-core/src/types.rs`
- `crates/magatzem-ui/src/catalog_view.rs`
- `crates/magatzem-desktop/src/app_service.rs`

**Estimated scope:** M

---

## C04: After T12-T14
- [x] `cargo test --workspace --locked` pasa (212 passed, 0 failed; `cargo clippy --workspace --all-targets -- -D warnings` limpio)
- [ ] Probado: wizard estable, categorías configurables, SKU/barcode y jerarquía `P03-E06-N03`
- [x] User review is complete

---

## T15: Rediseño de Reposición (`F09`) y Recepción con vista propia e historial (`F19`, `F21`)

**Status:** Done

**Description:** Pasar catálogo y proveedores a `RestockView` para permitir crear pedidos manuales, buscar/agregar artículos con `SearchableCombobox`, quitar líneas, asignar proveedor y editar/cancelar borradores (`F09`). Rediseñar `ReceivingView` con dos sub-vistas claras: bandeja/historial propio de recepciones (pendientes y completadas) y flujo de conteo guiado donde `"X / Y contadas"` cuente solo líneas confirmadas/tocadas, `Lote`/`Caducidad` aparezcan solo con cantidad `> 0`, y al confirmar muestre resumen post-recepción (`F19`, `F21`).

**Acceptance criteria:**
- [x] En Reposición se puede crear una orden manual agregando artículos del catálogo y eligiendo proveedor.
- [x] En Recepción a ciegas el contador inicia en `0 / N contadas` y `Lote`/`Caducidad` solo se muestran en líneas con cantidad `> 0`.
- [x] Al confirmar una entrega, Recepción cambia a estado completado/resumen y ofrece historial separado de pendientes.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui -p magatzem-desktop --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Crear reposición manual, enviarla, recibirla y verificar historial + resumen.

**Dependencies:** T04, T08, T11

**Files likely touched:**
- `crates/magatzem-ui/src/restock_view.rs`
- `crates/magatzem-ui/src/receiving_view.rs`
- `crates/magatzem-desktop/src/app_service.rs`
- `crates/magatzem-desktop/src/shell.rs`

**Estimated scope:** M

---

## T16: Paginación global en las 20 tablas/listas (`F22`), Analítica limpia (`F14`) y menú `•••` en Admin (`F15`)

**Status:** Done

**Description:** Integrar `TablePagination` (20 ítems por página por defecto, configurable en `local_meta`) en todas las tablas y listas de la aplicación (`F22`), retirar `"Plantillas iniciales de catálogo"` de `AnalyticsView` (moviéndolo a Catálogo) y añadir estado vacío claro cuando no haya histórico ni costos (`F14`), y reemplazar los 4 botones de permisos RBAC en `WorkspaceAdminView` por un menú contextual `•••` deshabilitando cambios sobre `Owner` (`F15`).

**Acceptance criteria:**
- [x] Todas las tablas del sistema paginan por defecto a 20 filas y permiten configurar el tamaño de página.
- [x] Analítica muestra únicamente KPIs/análisis y un estado vacío comprensible cuando no hay movimientos suficientes (sin mezclar plantillas).
- [x] Administración de usuarios gestiona permisos desde un menú `•••` limpio por fila y protege al rol `Owner`.

**Verification:**
- [x] Focused tests: `cargo test -p magatzem-ui -p magatzem-storage --locked`
- [x] Build or broader check: `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] Manual check: Verificar paginación, vista de Analítica y menú `•••` en Administración.

**Dependencies:** T04, T13

**Files likely touched:**
- `crates/magatzem-ui/src/analytics_view.rs`
- `crates/magatzem-ui/src/workspace_admin_view.rs`
- `crates/magatzem-ui/src/dashboard.rs`
- `crates/magatzem-ui/src/catalog_view.rs`
- `crates/magatzem-ui/src/incidents_view.rs`

**Estimated scope:** M

---

## C05: After T15-T16
- [x] `cargo test --workspace --locked` (218 passed, 0 failed, 0 ignored) y `cargo clippy --workspace --all-targets -- -D warnings` pasan
- [ ] Verificados los 31 puntos (`F01`–`F31`) de punta a punta *(auditoría automatizada y tests en verde; recorrido manual de UI pendiente)*
- [ ] User review is complete
