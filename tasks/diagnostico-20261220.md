# Diagnóstico Técnico de Causa Raíz (`F01`–`F31`)

- **Fecha:** 2026-12-20
- **Backlog origen:** [backlog-bugs-ux.md](backlog-bugs-ux.md)
- **Plan de implementación cliente:** [P-20261220-01-client-auth-ux-overhaul/plan.md](P-20261220-01-client-auth-ux-overhaul/plan.md) (`Draft`)
- **Plan de implementación backend:** [P-20261220-01-api-auth-catalog-fixes/plan.md](../../magatzem-api/tasks/P-20261220-01-api-auth-catalog-fixes/plan.md) (`Draft`)

Los 31 puntos reportados (más **3 bugs adicionales** detectados durante el análisis) convergen en **7 causas estructurales** concretas en `magatzem` y `magatzem-api`.

---

## 1. Autenticación y Sesión (`F01`, `F02`)

### `F01` — Sesión de Authentik expira rápido y no se refresca
El cliente implementa refresco proactivo (`DEFAULT_REFRESH_LEEWAY_SECS = 30`, `crates/magatzem-sync/src/auth.rs:14, 390-402`) y reactivo en HTTP `401` (`crates/magatzem-sync/src/http_client.rs:560-615`), además de solicitar `DEFAULT_OIDC_SCOPES = "openid profile email offline_access"` (`crates/magatzem-sync/src/oidc.rs:33, 55`). La sesión muere rápidamente por cinco causas combinadas:
1. **Authentik omite `refresh_token` y `magatzem` acepta la sesión no refrescable:** Pedir `offline_access` no es suficiente si el Provider OAuth2 en goauthentik no tiene asignado el *Scope Mapping* `offline_access`. `StoredSession::from_oidc_token` (`crates/magatzem-sync/src/session_store.rs:305-329`) persiste `refresh_token: None` sin advertencia. Al acercarse la expiración del `access_token` (5–10 min por defecto), `AuthManager::run_single_flight_refresh` (`auth.rs:470-494`) cae en `(None, _, _)`, borra el keyring (`clear_session_if_access_token`) y emite `SyncError::SessionExpired`.
2. **Cualquier `400`/`401` en `POST token_endpoint` borra el keyring:** `post_token_form` (`oidc.rs:549-551`) convierte todo `400`/`401` (por ejemplo, Provider `Confidential` en lugar de `Public` o fallo de rotación) en `SessionExpired`, y `AuthManager::commit_expired_session` (`auth.rs:541-543, 581-608`) ejecuta `self.store.clear()`.
3. **Apagón de diagnóstico:** `WorkerRuntime::perform_sync_cycle` (`crates/magatzem-desktop/src/sync_worker.rs:726-733`) descarta `SyncError::SessionExpired { message }` sin registrarlo y muestra siempre `"Tu sesión expiró. Inicia sesión para reanudar la sincronización."`.
4. **Límite de Windows Credential Manager (2560 bytes UTF-16):** Los tokens JWT de Authentik (`access_token` + `refresh_token`) pueden superar el límite del almacén de credenciales de Windows (en `crates/magatzem-sync/src/session_store.rs:26-258` ya existe un diff sin commitear implementando almacenamiento fragmentado).
5. **Margen ajustado frente a SSE:** `DEFAULT_REFRESH_LEEWAY_SECS` (30 s) coincide con `DEFAULT_SYNC_POLL_INTERVAL` (30 s, `app_service.rs:47`) y `AUTHENTIK_CLOCK_SKEW` (30 s), mientras el stream SSE en `magatzem-api/internal/sync/http/handler.go:353-364` corta sin `clockSkew` enviando `event: revoked`, y `pump_sse_body` (`crates/magatzem-sync/src/sse.rs:679-681`) ignora `frame.event == "revoked"`.

### `F02` — Login nativo gestionado por `magatzem-api` (sin navegador externo)
- **Acoplamiento actual en cliente:** `crates/magatzem-sync/src/oidc.rs:1-738` acopla el flujo a `provider == "authentik"`, servidor loopback TCP (`LoopbackCallbackListener`) y llamadas directas al `token_endpoint` de Authentik; `shell.rs:984-986` abre el navegador con `cx.open_url`; `dashboard.rs:914-1020` solo tiene el botón de Authentik y `components/input.rs` no soporta modo contraseña enmascarado.
- **Restricción de goauthentik:** Authentik no soporta `grant_type=password` (ROPC) para flujos estándar. `magatzem-api` debe autenticar contra la **Flow Executor API** (`/api/v3/flows/executor/{flow-slug}/`, fuera de transacciones PostgreSQL) y emitir su propio access JWT + refresh token opaco rotativo en `magatzem.refresh_tokens`, resolviendo `F01` y `F02` simultáneamente.

---

## 2. Motor de Edición de Texto Nativo en GPUI (`F06`, `F07`, `F11`, `F12`)

**Causa raíz única:** `Cargo.toml:19-20` fija `gpui = "=0.3.0"` y **`gpui-component` no está instalado**. Todos los campos de texto son `div()` sin estado en `crates/magatzem-ui/src/components/input.rs`, mutando `String` planos en **8 copias duplicadas de `handle_key_down`** (`dashboard.rs:835`, `catalog_view.rs:904`, `item_detail.rs:800`, `cycle_count_view.rs:349`, `incidents_view.rs:431`, `restock_view.rs:434`, `receiving_view.rs:324`, `workspace_admin_view.rs:658`). Ningún tipo implementa `gpui::EntityInputHandler` ni `window.handle_input`.

- **`F06` (Cursor estático):** `render_text_caret` (`input.rs:40-47`) dibuja un `div().w(px(2.0)).h(px(18.0))` fijo sin estado ni temporizador de parpadeo.
- **`F07` (Sin selección de texto ni atajos):** Los inputs usan `div().child(value.to_string())` sin rango de selección, sin `Ctrl+A` / `Ctrl+C` / `Ctrl+X` / `Delete` (en `restock_view.rs:434-487` falta incluso `Ctrl+V`). Los textos de solo lectura tampoco usan `InteractiveText`.
- **`F11` (Tildes insertan comilla `Apareci'ó`):** En Windows (`gpui_platform_windows-0.3.0/src/events.rs:1666-1696`), `WM_KEYDOWN` llama a `ToUnicode(..., 0x4)` y en teclas muertas (`´`) devuelve `key_char = Some("'")`. Como las 8 vistas hacen `buf.push_str(text)` directamente desde `event.keystroke.key_char` (ej. `incidents_view.rs:495-501`, `catalog_view.rs:1043-1050`), se inserta `'` en la tecla muerta y `ó` en la vocal siguiente. Implementar `EntityInputHandler` delega la composición al flujo `WM_CHAR`/IME (`replace_text_in_range`).
- **`F12` (Flechas no mueven el cursor):** No existe `cursor_offset`; el caret se renderiza siempre al final y ningún `handle_key_down` procesa `left`, `right`, `home`, `end` ni `delete`.

---

## 3. Recepción, Reposición e Incidencias (`F09`, `F13`, `F19`, `F20`, `F21`)

### `F20` (Crítico) — Notas en inglés al recibir y error `"Elemento o contexto no disponible localmente (incidents_view)."`
1. **Origen en inglés:** `magatzem-api/internal/inventory/application/restock_service.go:1258-1277` (`ReceiveTx`) genera literalmente `"%s quantity mismatch: counted %d vs requested %d (discrepancy %+d)."` (`"Blind receiving"` / `"Restock receiving"`), sobrescribiendo la nota optimista en español de `ops_outbox.rs:4088-4107` al sincronizar.
2. **Por qué falla resolverlas (`incidents_view`):**
   - `Storage::enqueue_receive_restock_order` (`crates/magatzem-storage/src/ops_outbox.rs:4085-4169`) guarda las discrepancias como `IncidentProjection` dentro de `local_intents` (`intent_kind = 'restock_receive'`) con un `Uuid::now_v7()` efímero, sin insertar en `incidents_view`.
   - `load_folded_incidents` (`crates/magatzem-storage/src/queries.rs:2225`) fusiona `load_restock_receive_discrepancies` en la lista visible de `IncidentsView`, mostrando botones `Resolver` / `Descartar`.
   - `Storage::enqueue_resolve_incident` (`ops_outbox.rs:3323-3356`) solo consulta `incidents_view`, `incident_upsert` e `incident_resolve`, nunca `restock_receive`, lanzando `StorageError::NotFound { entity: "incidents_view" }` mapeado en `app_service.rs:186-188`.
   - Además, `ReceiveRestockOrder` (`schemas.go:1098-1107`, `ops_outbox.rs:4117-4129`) no envía el UUID de discrepancia generado por el cliente, por lo que `incident_service.go:163` crea un `uuid.NewV7()` distinto en servidor.
3. **Bug bonus (desalineación RBAC):** `incidents_view.rs:407` y `ops_outbox.rs:3320` exigen `inventory_use`, mientras `magatzem-api` (`incident_service.go:358`, `incident_handler.go:64`) exige `inventory_manage`.

### `F13` — Nota de resolución al cerrar incidencias
- No existe `resolution_note` en `incidents` ni en PostgreSQL (`0002_catalog_stock_batches_operations.sql:380-410`) ni en SQLite (`0001_init.sql:311-331`).
- `incident_repo.go:105` ejecuta `SET notes = COALESCE($5, notes)` (sobrescribiría la descripción original). `IncidentsView::trigger_resolve` (`incidents_view.rs:400-429`) envía `notes: None` directamente sin modal.

### `F09` — Reposición poco intuitiva / sin flujo manual
- `read_restock_data` (`crates/magatzem-desktop/src/app_service.rs:1380-1455`) solo pasa `suggestion_groups` (`current_qty <= min_stock`) y `orders` a `RestockView` — omite el catálogo de artículos y la lista de proveedores.
- `RestockView` (`crates/magatzem-ui/src/restock_view.rs:634-1070, 1159-1167`) no tiene CTA para crear pedido manual, agregar/quitar artículos, elegir proveedor ni editar/cancelar borradores (pese a que `RestockService.UpdateTx` en `magatzem-api` ya lo soporta).

### `F19` & `F21` — Recepción confusa, contador falso `14 / 14` y pantalla pegada
- **Contador `14 / 14 contadas` con todo en `0`:** `read_receiving_data` (`app_service.rs:1493-1499`) inicializa `counted_text = "0"` en recepción a ciegas, y `receiving_view.rs:504-510` cuenta toda línea con `counted_text.trim().parse::<u32>().is_ok()`.
- **`Lote *` y `Caducidad *` con cantidad `0`:** `receiving_view.rs:704-751` usa `.when(is_expirable, ...)` sin validar `counted_qty > 0`, aunque `submit_receive` solo los exige si `counted_qty > 0`.
- **Pantalla pegada tras confirmar (`F21`):** `DesktopAppService::receive_restock_order` (`app_service.rs:937`) recarga el mismo `order_id`, y `ReceivingView::render` (`receiving_view.rs:450-825`) mantiene encabezado e inputs editables incluso cuando `status == Received`. Falta una vista propia de pendientes e historial.

---

## 4. Tablero, Conteo Rápido, Traslados y Ficha Técnica (`F03`, `F18`, `F29`, `F30`, `F31`)

- **`F03` (`+1` engañoso en caducables):** `DailyDashboardView::render_row` (`dashboard.rs:1529-1548`) dibuja `render_stepper_button` (sin soporte `disabled` en `button.rs:154-214`) para todas las filas; `trigger_quick_adjust` (`dashboard.rs:765-772`) rechaza `+1` en `ExpirableConsumable`.
- **`F18` (`Ingresar lote` navega fuera de Conteo Rápido):** `CycleCountView` delega en `DesktopRootView::open_batch_intake_from_cycle_count` (`shell.rs:467-479`), que cambia a `AppSection::ItemDetail`. Además, `"Volver"` apunta siempre a `AppSection::Dashboard` (`shell.rs:626-630`) y guardar el lote no regresa ni recarga `CycleCountView`.
- **`F29` & `F30` (Traslados y error `"Saldo insuficiente: disponible 0, ajuste solicitado -1."`):**
  El error viene de `validate_and_compute_movement_delta` (`crates/magatzem-storage/src/outbox.rs:908-931`) → `format_storage_error` (`app_service.rs:163-171`), causado por cuatro fallos:
  1. **Carrera `+1` → `Ficha`:** `start_adjust_worker` (`shell.rs:1947-2019`) drena `pending_adjustments` de forma asíncrona y solo refresca `dashboard`, nunca `item_detail`; abrir `Ficha` enseguida puede leer `0` antes del commit.
  2. **`transfer_src_loc` pegado en `(0)`:** `set_data_internal` (`item_detail.rs:753-764`) y `open_transfer_modal` (`item_detail.rs:314-328`) no re-seleccionan un origen con `folded_qty > 0` al recargar el mismo artículo.
  3. **Swap silencioso a `(0)`:** `set_transfer_destination` (`item_detail.rs:496-519`) reasigna `transfer_src_loc` a la primera ubicación de `all_locations` (incluso con `0` stock) cuando se pulsa en destino el mismo ID que el origen.
  4. **Controles permisivos y mensaje confuso:** `render_transfer_modal` (`item_detail.rs:1135-1258`) y el botón de fila `Trasladar` (`1557-1617`) permiten seleccionar y enviar traslados con origen `(0)` sin validación previa en UI, y muestran `requested_delta` negativo (`-1`).
- **`F31` (`Resumen técnico` medio vacío):** `spec_cell` (`item_detail.rs:2088-2104`) solo define `.min_w(px(140.0))` sin `.flex_1()` ni grilla, empacando celdas a la izquierda (`item_detail.rs:947-1133`). `photo_box` nunca muestra la imagen real aunque exista `photo_local_path`, y faltan datos útiles del modelo (`default_location_id`, `preferred_supplier_id`, notas, costos/empaque).

---

## 5. Modales, Catálogo, Ubicaciones, Comboboxes, Toasts y Paginación (`F04`, `F05`, `F08`, `F10`, `F16`, `F17`, `F22`, `F23`–`F28`)

- **`F04` (Sidebar sin sombra en modales):** `DesktopRootView::render` (`shell.rs:2069-2093`) separa sidebar y cuerpo en `flex_row()`. Cada vista monta `render_modal` (`components/modal.rs:137-155`) dentro del panel derecho, dejando el sidebar sin scrim y clickeable en Catálogo, Incidencias, Ficha y Reposición.
- **`F05` & `F17` (Modal de artículo se redimensiona y está saturado):** `render_modal` (`modal.rs:39-52`) no fija altura y `render_item_modal` (`catalog_view.rs:1812-2223`) apila hasta 11 campos, 4–5 grupos de chips, subformulario Multi-UOM, foto y bloques condicionales (`fefo-expiry-hint`, `reusable-asset-fields`).
- **`F08` (Ubicaciones jerárquicas + `P03-E06-N03`):** `parent_id`, FK compuesta, chequeo de ciclos y `view=tree` **ya existen** en PostgreSQL, Go y SQLite (`0002_*.sql:3-35`, `location_service.go:103-172`, `0001_init.sql:18-46`, `ops_outbox.rs:683-835`), pero `DesktopAppService::save_catalog_location` (`app_service.rs:545-590`) hardcodea `parent_id: None` y `CatalogView` lo omite. Faltan `level` y `position` en `location_type` y un generador de código jerárquico.
- **`F10` (Buscador en chips en vez de dropdown):** `incidents_view.rs:520-614` muestra chips en una caja de `132 px`. El mismo antipatrón aparece en otros 8 selectores (Catálogo, Traslados, Lotes, Tablero, Conteo Rápido y Recepción).
- **`F23` (Categorías):** No existe tabla `categories` ni `/v1/categories`; `items.category` es texto libre `NOT NULL`.
- **`F24`–`F27` (Nivel par, SKU, Barcode, Factor base):**
  - `par_level` es el stock objetivo al reponer, sin texto explicativo en UI (`catalog_view.rs:1994-2011`).
  - `sku` y `barcode` son opcionales en DB con índices únicos parciales, sin autogeneración.
  - **Bug bonus (escáner HID):** en `CatalogView::handle_key_down` (`catalog_view.rs:989-1005`), `Enter` en `ItemBarcode` envía el formulario completo.
  - `factor_to_base` (`item_uoms`) aparece solo como `"Factor base"` con `"10"` prellenado, sin equivalencia legible.
- **`F16` & `F28` (Toasts vs banners inline):** No existe componente toast; todas las vistas insertan `render_feedback_banner` / `render_banner` (`components/panel.rs:113-121, 436-489`) inline (ej. `shell.rs:1799-1805` en `F28`).
- **`F22` (Paginación):** Cero paginación en las **17 tablas** de las 9 vistas (más bandeja de revisión). Solo existe `LIMIT 200` fijo en `queries.rs:2094-2101`.

---

## 6. Analítica y Administración de Usuarios (`F14`, `F15`)

- **`F14` (Analítica + plantillas + `0.00`/`N/D`):** `AnalyticsView` (`analytics_view.rs:760-826`) mezcla `"Plantillas iniciales de catálogo"` al pie; el backend (`abc.go:116-137`, `analytics.go:144-205`) emite filas para todo SKU activo aunque no tenga movimientos y la UI no muestra estado vacío sin histórico. **Bug estructural bonus:** ni plantillas ni el alta de artículos en escritorio permiten informar `last_unit_cost`, `ordering_cost` o `holding_cost_annual` (`app_service.rs:531-533` los fija en `None`), dejando la cobertura de costos en `0%` y EOQ siempre en `N/D`.
- **`F15` (Botones RBAC + banner rojo vacío):** `workspace_admin_view.rs:842-905` mete 4 `render_filter_chip` (~`396 px`) en una columna de `340 px` (forzando 2 filas) y deja editar filas `Owner` (rechazado con HTTP 400 en `workspaces/application/service.go:229-231`). El banner rojo vacío ocurre porque `render_banner` (`panel.rs:436-489`) y `set_online_error` (`workspace_admin_view.rs:388-391`) no filtran cadenas vacías/blancas, `online_error` se comparte entre cargas paralelas sin limpiarse al cambiar de pestaña, y el contenedor de texto (`panel.rs:477`) carece de `.flex_1()` dentro de `.overflow_hidden()`.
