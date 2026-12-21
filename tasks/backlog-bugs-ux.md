# Backlog de Bugs, Errores Críticos y Mejoras UX/UI

- **Fecha de creación:** 2026-12-19
- **Estado:** Diagnóstico completado — planes en `Draft` esperando aprobación
- **Diagnóstico técnico:** [diagnostico-20261220.md](diagnostico-20261220.md)
- **Plan de corrección (cliente):** [P-20261220-01-client-auth-ux-overhaul/plan.md](P-20261220-01-client-auth-ux-overhaul/plan.md)
- **Nota:** Documento vivo para registrar los reportes enviados por el usuario (`F01`–`F31`). Si el usuario envía más puntos (`F32+`), se añadirán aquí.

---

## Índice Rápido (`F01`–`F31`)

| ID | Resumen | Tipo | Repos | Área | Estado |
|---|---|---|---|---|---|
| `F01` | Sesión de Authentik dura poco / no se refresca correctamente | Bug crítico | `magatzem` + `magatzem-api` | Autenticación | Pendiente |
| `F02` | Login nativo dentro de la app sin abrir navegador externo (API gestiona token) | Arquitectura / UX | `magatzem` + `magatzem-api` | Autenticación | Pendiente |
| `F03` | Botón `+1` habilitado en consumibles caducables que luego falla con error | Bug / UX | `magatzem` | Conteo Rápido / Tablero | Pendiente |
| `F04` | Modal "Nuevo artículo" deja el panel lateral izquierdo sin sombra/scrim | Bug visual | `magatzem` | Catálogo / Modales | Pendiente |
| `F05` | Modal de agregar artículo se redimensiona según tipo (evaluar wizard) | UX / Diseño | `magatzem` | Catálogo / Modales | Pendiente |
| `F06` | Cursor (`\|`) estático al escribir en inputs, sin parpadeo nativo | UX / Input | `magatzem` | Edición de texto GPUI | Pendiente |
| `F07` | No se puede seleccionar texto ni usar acciones nativas (copiar/pegar/Ctrl+A) | Bug / Input | `magatzem` | Edición de texto GPUI | Pendiente |
| `F08` | Rediseñar "Nueva ubicación" como jerarquía de almacén + código `P03-E06-N03` | Feature / UX | `magatzem` + `magatzem-api` | Ubicaciones / Catálogo | Pendiente |
| `F09` | Solicitar reposición no es intuitivo ni muestra cómo agregar artículos | UX / Flujo | `magatzem` (+ revisar `magatzem-api`) | Reposición | Pendiente |
| `F10` | "Filtrar artículo por nombre..." lista chips debajo en vez de dropdown | UX / Componente | `magatzem` | Formularios / Incidencias | Pendiente |
| `F11` | Tildes/acentos (dead keys) insertan la comilla junto a la vocal (`Apareci'ó`) | Bug / Input | `magatzem` | Edición de texto GPUI | Pendiente |
| `F12` | No se puede mover el cursor con las teclas de flecha | Bug / Input | `magatzem` | Edición de texto GPUI | Pendiente |
| `F13` | Resolver una incidencia debe pedir nota de resolución para trazabilidad | Feature / UX | `magatzem` + `magatzem-api` | Incidencias | Pendiente |
| `F14` | Analítica confusa y mezcla "Plantillas iniciales de catálogo" abajo | UX / Arquitectura UI | `magatzem` | Analítica | Pendiente |
| `F15` | Administración de usuarios: reemplazar botones RBAC por menú de puntitos (`•••`) | UX / Diseño | `magatzem` | Administración | Pendiente |
| `F16` | Reemplazar banners inline molestos por notificaciones / toast flotantes | UX / Diseño | `magatzem` | Notificaciones globales | Pendiente |
| `F17` | Rediagramar formulario de agregar artículo (mucha carga visual, falta simplicidad) | UX / Diseño | `magatzem` | Catálogo / Modales | Pendiente |
| `F18` | Ingresar lote desde Conteo Rápido navega a la ficha; evaluar flujo en misma ventana | Bug / UX | `magatzem` | Conteo Rápido | Pendiente |
| `F19` | Recepción / Recepción a ciegas es muy confusa y no se entiende | UX / Rediseño | `magatzem` (+ revisar `magatzem-api`) | Recepción | Pendiente |
| `F20` | Recepción genera incidencias con notas en inglés y no deja resolverlas (`incidents_view`) | Bug crítico | `magatzem` + `magatzem-api` | Incidencias / Recepción | Pendiente |
| `F21` | Pantalla de Recepción sin vista propia: tras recibir sigue mostrando lo mismo | UX / Arquitectura UI | `magatzem` (+ revisar `magatzem-api`) | Recepción | Pendiente |
| `F22` | Paginación en TODAS las tablas (máximo 20 ítems por defecto, configurable) | Feature / UX | `magatzem` (+ revisar `magatzem-api`) | Tablas globales | Pendiente |
| `F23` | Categoría en Nuevo artículo debe venir de lista configurable (crear/renombrar), no texto libre | Feature / UX | `magatzem` + `magatzem-api` | Catálogo / Categorías | Pendiente |
| `F24` | "Nivel par" no se entiende qué significa (mejorar terminología/explicación) | UX / Copy | `magatzem` | Catálogo / Terminología | Pendiente |
| `F25` | El SKU debe generarse automáticamente | Feature / UX | `magatzem` (+ revisar `magatzem-api`) | Catálogo | Pendiente |
| `F26` | Código de barras: autogenerable (interno), escaneable o escribible, y opcional | Feature / UX | `magatzem` (+ revisar `magatzem-api`) | Catálogo | Pendiente |
| `F27` | "Factor base" en Multi-UOM no se entiende qué es (mejorar copy/UX) | UX / Copy | `magatzem` | Catálogo / Terminología | Pendiente |
| `F28` | Mostrar toast/notificación al agregar un artículo nuevo (en lugar de banner inline) | UX / Notificaciones | `magatzem` | Catálogo / Notificaciones | Pendiente |
| `F29` | Mejorar diseño y UX del modal "Trasladar existencias" | UX / Diseño | `magatzem` | Ficha / Traslados | Pendiente |
| `F30` | Bug/mensaje confuso en traslado: con existencia 1 falla indicando saldo 0 / ajuste `-1` | Bug / UX | `magatzem` + `magatzem-api` | Ficha / Traslados | Pendiente |
| `F31` | Mejorar contenido, jerarquía y aprovechamiento de espacio en "Resumen técnico" | UX / Diseño | `magatzem` | Ficha de artículo | Pendiente |

---

## Detalle por Área

### 1. Autenticación y Sesión (`F01`, `F02`)

- **`F01` — Sesión de Authentik dura demasiado poco / no se refresca correctamente**
  - **Descripción:** La sesión de Authentik expira demasiado rápido y simplemente no se está refrescando automáticamente.
  - **Evidencia visual (Captura 1):** Tarjeta "Sesión con Authentik — Autenticación segura vía goauthentik (PKCE)" mostrando el banner rojo `"Tu sesión expiró. Inicia sesión para reanudar la sincronización."` y el botón naranja `"Iniciar sesión con Authentik"`.
  - **Repos:** `magatzem` + `magatzem-api`.

- **`F02` — Login nativo dentro de la aplicación (sin navegador externo)**
  - **Descripción:** Es preferible que la aplicación muestre su propia pantalla de login, mientras el API (`magatzem-api`) se encarga de realizar la autenticación y entregar el token al cliente de escritorio. Así se evita sacar al usuario de la aplicación abriendo un navegador externo.
  - **Repos:** `magatzem` + `magatzem-api`.

---

### 2. Edición de Texto Nativa en GPUI (`F06`, `F07`, `F11`, `F12`)

- **`F06` — Cursor (`|`) estático en campos de texto**
  - **Descripción:** Al escribir, el pipe (`|`) que marca el cursor permanece completamente estático (no parpadea), lo cual no da la sensación nativa de que el campo está activo y listo para escribir.
  - **Evidencia visual (Captura 4):** Close-up del campo `Nombre *` con caret vertical naranja fijo antes del placeholder `Ej. Guantes...`.
  - **Repo:** `magatzem`.

- **`F07` — Falta de selección de texto y funciones nativas de sistema operativo**
  - **Descripción:** No se puede seleccionar texto en ninguna parte de la aplicación; carece de funciones básicas nativas de cualquier aplicación de escritorio (selección con ratón/teclado, copiar/pegar, `Ctrl+A`).
  - **Repo:** `magatzem`.

- **`F11` — Error al escribir con acentos / tildes (dead keys)**
  - **Descripción:** Al escribir palabras con tilde, se inserta el carácter de comilla/acento junto con la vocal acentuada en lugar de componer únicamente la vocal.
  - **Evidencia visual (Captura 8):** Campo `Notas de incidencia` mostrando `Apareci'ó|`.
  - **Repo:** `magatzem`.

- **`F12` — No se puede mover el cursor con las teclas**
  - **Descripción:** Las teclas de dirección (flechas izquierda/derecha, etc.) no permiten desplazar el cursor dentro de los campos de texto.
  - **Repo:** `magatzem`.

---

### 3. Conteo Rápido, Tablero y Artículos Caducables (`F03`, `F18`)

- **`F03` — Botón `+1` engañoso en consumibles caducables (`expirable_consumable`)**
  - **Descripción:** En artículos que son consumibles caducables, la UI muestra el botón `+1` activo como si se pudiera incrementar la existencia directamente, pero al presionarlo aparece el error `"Los consumibles caducables requieren lote y fecha de caducidad para ingresos (+1)."`. No se debe mostrar un botón habilitado que engaña al usuario para luego rechazar la acción.
  - **Evidencia visual (Captura 2):** Tabla de conteo mostrando filas con `0 bot.` / `0 paq.` y botones `-1`, `+1` (blanco destacado), `-> Ficha`, junto con el banner rojo superior de error.
  - **Repo:** `magatzem`.

- **`F18` — Ingresar lote desde Conteo Rápido saca al usuario a la ficha del artículo**
  - **Descripción:** En Conteo Rápido, al hacer clic para ingresar lote en artículos que requieren caducidad, la aplicación navega a la ficha del artículo y levanta el modal allí en lugar de abrirlo en la misma ventana.
  - **Nota de diseño:** Evaluar junto con `F03` una decisión integral sobre cómo deben comportarse los artículos caducables dentro de Conteo Rápido (si abren modal de lote in-place, si reemplazan el `+1` por una acción explícita de `+ Lote`, etc.).
  - **Evidencia visual (Captura 14):** Ficha de `Adhesivo epóxico bicomponente` abierta en segundo plano con el modal `Ingresar lote con vencimiento` (`Ubicación destino *`, `Código lote *`, `Caducidad (AAAA-MM-DD) *`, `Cantidad *`, `Motivo (opcional)`).
  - **Repo:** `magatzem`.

---

### 4. Catálogo, Formularios, Modales y Ubicaciones (`F04`, `F05`, `F10`, `F17`, `F08`)

- **`F04` — Modal de agregar artículo deja el panel lateral sin sombra**
  - **Descripción:** Al abrir el modal `"Nuevo artículo"` en Catálogo, el fondo oscuro/scrim cubre el área de contenido pero deja la barra lateral izquierda sin sombreado. El overlay del modal debe cubrir el 100% de la ventana.
  - **Evidencia visual (Captura 3):** El panel izquierdo (`Almacén Principal`, menú de navegación, botones `Modo oscuro` / `Contraer panel`) permanece blanco brillante mientras el resto de la pantalla tiene fondo atenuado.
  - **Repo:** `magatzem`.

- **`F05` — Modal de agregar artículo se redimensiona según el tipo de artículo**
  - **Descripción:** El modal `"Nuevo artículo"` cambia de tamaño/altura dinámicamente al cambiar entre `Consumible`, `Caducable (FEFO)` y `Activo reutilizable`. Debe evitarse el redimensionamiento brusco; explorar una solución con dimensiones estables, como un flujo tipo **wizard** por pasos.
  - **Evidencia visual (Capturas 3 y 13):** En `Consumible` el modal es compacto y centrado; al seleccionar `Activo reutilizable` crece verticalmente ocupando casi toda la altura de la pantalla para incluir `Estado operativo del activo`, `Próx. mantenimiento` y `Notas mantenimiento`.
  - **Repo:** `magatzem`.

- **`F17` — Rediagramar el formulario de agregar artículo (exceso de carga visual)**
  - **Descripción:** El formulario actual tiene demasiada carga visual y viola los principios de simplicidad. Debe rediseñarse y diagramarse mejor (muy relacionado con `F05` y la idea de wizard/agrupación limpia).
  - **Evidencia visual (Captura 13):** Modal con múltiples filas de chips, campos de SKU/código de barras, stock mínimo/par, UOM base, ubicación, bloque de mantenimiento, subformulario Multi-UOM (`UOM Código`, `Etiqueta UOM`, `Factor base`, `+ Añadir UOM`) y botón de foto en una sola vista densa.
  - **Repo:** `magatzem`.

- **`F10` — "Filtrar artículo por nombre..." muestra todos los artículos abajo en lugar de dropdown**
  - **Descripción:** El campo `"Filtrar artículo por nombre..."` (en `Artículo relacionado (opcional)`) despliega todos los artículos como botones/chips debajo del buscador y se cortan al borde del contenedor. Debe funcionar como un campo de búsqueda con **dropdown / combobox** que filtre y muestre las coincidencias al escribir.
  - **Evidencia visual (Captura 7):** Input `"Filtrar artículo por nombre..."` seguido de varias filas de botones (`✓ Sin artículo`, `Aceite de oliva extra virgen 500ml`, `Adhesivo epóxico bicomponente`, etc.) cortándose verticalmente abajo.
  - **Repo:** `magatzem`.

- **`F08` — Rediseñar "Nueva ubicación" como jerarquía de almacén con código autogenerado**
  - **Descripción:** Las ubicaciones tienen sentido para saber dónde está cada artículo, pero `"Nueva ubicación"` debería enfocarse como `"Nuevo almacén"` / estructura jerárquica real:
    - Almacén (de cualquier tipo) -> Pasillos -> Estantes / Anaqueles / Racks / Bibliotecas / Tramos / Módulos -> Nivel (`Nivel 1`, `Nivel 2`, ...) -> Posición.
    - Generación automática de código legible siguiendo la jerarquía, por ejemplo: `P03-E06-N03` (Pasillo 3, Estante 6, Nivel 3).
  - **Evidencia visual (Captura 5):** Modal actual `"Nueva ubicación"` con campos planos `Nombre ubicación *`, `Código *`, `Tipo de espacio` (`Almacén`, `Zona`, `Pasillo`, `Estantería`, `Contenedor`) y `Rol operativo` (`Picking`, `Reserva`, `Muelle`, `Cuarentena`, `Tránsito`).
  - **Repos:** `magatzem` + `magatzem-api`.

- **`F23` — Categoría en Nuevo artículo desde lista configurable (no texto libre)**
  - **Descripción:** En `"Nuevo artículo"`, el campo `Categoría *` no debe ser de texto libre escribible, sino seleccionarse de una lista de categorías del sistema/almacén. Además, los usuarios deben poder configurar esa lista a su gusto: crear nuevas categorías y renombrar las existentes.
  - **Evidencia visual (Captura 17 / Lote 2 #2):** Campo `Categoría *` mostrado como input de texto libre con valor `General|`.
  - **Repos:** `magatzem` + `magatzem-api`.

- **`F24` — "Nivel par" no se entiende qué significa**
  - **Descripción:** El concepto `"Nivel par"` en el formulario de artículo no resulta claro para el usuario; requiere mejor terminología, etiqueta más comprensible o ayuda contextual (por ejemplo, explicar que es el stock objetivo/máximo ideal al reponer).
  - **Evidencia visual (Captura 17 / Lote 2 #2):** Campo numérico `Nivel par` junto a `Stock mínimo` sin ninguna explicación.
  - **Repo:** `magatzem`.

- **`F25` — Autogeneración automática de SKU**
  - **Descripción:** El campo `SKU` debe generarse automáticamente en lugar de exigir que el usuario lo invente manualmente (permitiendo eventualmente ajustarlo si aplica).
  - **Evidencia visual (Captura 17 / Lote 2 #2):** Campo `SKU` con placeholder `GUA-01`.
  - **Repos:** `magatzem` (+ revisar `magatzem-api`).

- **`F26` — Código de barras opcional, autogenerable o escaneable/escribible**
  - **Descripción:** El `Código barras` debe ser opcional. Si el usuario usa códigos internos propios de la app, poder autogenerarlo; si el producto ya trae código, permitir escanearlo o escribirlo manualmente.
  - **Evidencia visual (Captura 17 / Lote 2 #2):** Campo `Código barras` con placeholder `84100000`.
  - **Repos:** `magatzem` (+ revisar `magatzem-api`).

- **`F27` — "Factor base" en Multi-UOM no se entiende**
  - **Descripción:** En `Presentaciones Multi-UOM (opcional)`, el campo `Factor base` no se entiende qué significa ni para qué sirve. Mejorar redacción, ejemplo visual o simplificar dentro del rediseño del formulario (`F05`/`F17`).
  - **Evidencia visual (Captura 17 / Lote 2 #2):** Subsección `Presentaciones Multi-UOM (opcional)` con `UOM Código`, `Etiqueta UOM`, `Factor base` (`10`) y `+ Añadir UOM`.
  - **Repo:** `magatzem`.

- **`F28` — Toast/notificación al agregar un artículo nuevo**
  - **Descripción:** Al crear un artículo nuevo se debe mostrar una notificación tipo **toast** clara confirmando que se agregó el artículo, en lugar del banner verde inline actual.
  - **Evidencia visual (Captura 18 / Lote 2 #3):** Banner verde inline `"Artículo guardado localmente."` empujando hacia abajo las tarjetas de `ARTÍCULOS`, `UBICACIONES` y `PROVEEDORES`.
  - **Repo:** `magatzem`.

---

### 5. Logística: Reposición y Recepción (`F09`, `F19`)

- **`F09` — Solicitar una reposición no es intuitivo**
  - **Descripción:** No se entiende qué se debe hacer en la pantalla ni cómo agregar artículos manualmente para solicitar una reposición.
  - **Evidencia visual (Captura 6):** Pantalla `"Sin proveedor asignado"` (`14 artículo(s) sugerido(s)`), selector superior derecho `Modo recepción: Estándar | A ciegas`, tabla con todos los artículos sugeridos prellenados con `CANTIDAD A PEDIR` y botones inferiores `Copiar para WhatsApp`, `Vista imprimible`, `Guardar borrador`, sin un flujo claro de creación/agregado de pedido.
  - **Repos:** `magatzem` (revisar alineación de contratos en `magatzem-api` si aplica).

- **`F19` — La pantalla de Recepción / Recepción a ciegas no se entiende**
  - **Descripción:** La experiencia actual de recepción es muy confusa y poco comprensible. Debe rediseñarse por completo para que el flujo de recibir mercancía sea claro y guiado.
  - **Evidencia visual (Captura 15):** Vista `"Recepción a ciegas"` con badge `Enviada · Sin proveedor`, contador `14 / 14 contadas` (pese a estar todas en `0`), lista plana de 14 artículos donde los caducables muestran campos `Lote *` y `Caducidad (AAAA-MM-DD) *` incluso con `CONTEO FÍSICO = 0`, y botón superior `Confirmar recepción`.
  - **Repos:** `magatzem` (revisar alineación de contratos en `magatzem-api` si aplica).

- **`F21` — Pantalla de Recepción sin interfaz propia y sin cambio tras recibir**
  - **Descripción:** Incluso después de haber recibido una entrega, la pantalla de Recepción sigue mostrando exactamente lo mismo; es decir, la vista no tiene una interfaz propia de estado/historial/recepciones pendientes, sino que depende únicamente de entrar a recibir desde Reposición.
  - **Repos:** `magatzem` (revisar alineación de contratos en `magatzem-api` si aplica).

---

### 6. Incidencias, Analítica, Administración y Notificaciones (`F13`, `F14`, `F15`, `F16`)

- **`F13` — Pedir nota de resolución al cerrar/resolver una incidencia**
  - **Descripción:** Al resolver una incidencia se debería solicitar obligatoria u opcionalmente una nota de resolución para dejar registro de qué ocurrió y cómo se solucionó.
  - **Evidencia visual (Captura 9):** Tabla de incidencias mostrando estado `Resuelta`, tipo `No catalogado`, artículo, ubicación y columna `NOTAS / EVIDENCIA` solo con la nota inicial (`aaparecio ahi`), sin nota de cierre.
  - **Repos:** `magatzem` + `magatzem-api`.

- **`F14` — Pantalla de Analítica confusa y mezcla "Plantillas iniciales de catálogo"**
  - **Descripción:** La pantalla de Analítica no se entiende para nada y mezcla `"Plantillas iniciales de catálogo"` en la parte inferior, lo cual no tiene relación con Analítica. Esta vista debe ser exclusivamente analítica y presentarse de forma comprensible (incluyendo estados iniciales sin histórico donde todo figura en `0.00` / `N/D`).
  - **Evidencia visual (Captura 10):** Tablas `Clasificación Pareto ABC (80/15/5)` y `Recomendaciones ROP / EOQ` (con valores en `0` / `0.00` / `N/D`), seguidas al final por la sección `Plantillas iniciales de catálogo` (`+ Almacén general`, `+ Ferretería y herramientas`, etc.).
  - **Repo:** `magatzem`.

- **`F15` — Administración de usuarios: reemplazar botones de permisos RBAC por menú `•••`**
  - **Descripción:** En administración de usuarios, el grupo de botones de permisos (`Lectura`, `Operación`, `Gestión`, `Analítica`) ocupa demasiado espacio y genera ruido visual; debería reemplazarse por un botón de menú contextual con puntitos (`•••`).
  - **Evidencia visual (Captura 11):** Columna `PERMISOS RBAC` con cuatro botones negros grandes en dos filas (`✓ Lectura`, `✓ Operación`, `✓ Gestión`, `✓ Analítica`). También se observa un banner rojo vacío arriba de la tabla.
  - **Repo:** `magatzem`.

- **`F16` — Reemplazar banners de mensajes inline por notificaciones / toast**
  - **Descripción:** Los mensajes de estado/error mostrados como banners fijos arriba del contenido resultan molestos y desplazan la interfaz; es preferible usar notificaciones tipo **toast** flotantes que se oculten automáticamente o puedan cerrarse sin empujar la pantalla.
  - **Evidencia visual (Capturas 9, 11, 12):** Banners verdes (`Incidencia actualizada.`) y rojos (`Los consumibles caducables requieren lote y fecha de caducidad...` y banner rojo vacío) insertados encima de las tablas.
  - **Repo:** `magatzem`.

- **`F20` — Recepción levanta incidencias con notas en inglés y no deja resolverlas**
  - **Descripción:** Al realizar una recepción se generan incidencias automáticamente, pero sus mensajes y notas aparecen en inglés dentro de una aplicación en español. Además, al intentar resolverlas no permite hacerlo.
  - **Evidencia visual (Captura 16 / Lote 2 #1):** Tabla de `Incidencias` con 14 filas abiertas (`Diferencia canti...`), notas `"Blind receiving quantity mismatch: counted 0 vs requested 60 (discrepancy -60)."` y banner rojo de error `"Elemento o contexto no disponible localmente (incidents_view)."` al intentar actuar sobre ellas.
  - **Repos:** `magatzem` + `magatzem-api`.

---

### 7. Ficha de Artículo, Traslados y Tablas Globales (`F22`, `F29`, `F30`, `F31`)

- **`F22` — Paginación en TODAS las tablas (20 ítems por defecto, configurable)**
  - **Descripción:** Todas las tablas de la aplicación deben incluir paginación, con un máximo por defecto de **20 ítems por página** y la posibilidad de configurar ese límite.
  - **Repos:** `magatzem` (revisar soporte en endpoints de `magatzem-api` si aplica).

- **`F29` — Mejorar el modal "Trasladar existencias"**
  - **Descripción:** El diseño y UX del modal `"Trasladar existencias"` es mejorable (selectores de origen/destino mediante chips que no escalan bien, permite elegir el mismo origen/destino o ubicaciones sin stock).
  - **Evidencia visual (Captura 19 / Lote 2 #4):** Modal `"Trasladar existencias"` con chips `Almacén Principal (0)`, `Pasillo 3 (0)` para origen, chips idénticos para destino, `Cantidad traslado *` (`1`) y `Motivo (opcional)`.
  - **Repo:** `magatzem`.

- **`F30` — Bug y mensaje confuso al trasladar existencias**
  - **Descripción:** Al intentar trasladar un objeto que tiene existencia `1`, el sistema falla indicando que la existencia quedaría en `-1`. En la captura del modal también se observa `Almacén Principal (0)` y el error `"Saldo insuficiente: disponible 0, ajuste solicitado -1."` (investigar posible desincronización de saldo local tras crear/ajustar stock, evitar permitir traslados desde ubicaciones con saldo 0, y corregir la redacción confusa de `"ajuste solicitado -1"`).
  - **Evidencia visual (Captura 20 / Lote 2 #5):** Banner rojo dentro del modal `"Trasladar existencias"`: `"Saldo insuficiente: disponible 0, ajuste solicitado -1."`.
  - **Repos:** `magatzem` + `magatzem-api`.

- **`F31` — Mejorar la información de "Resumen técnico" en la ficha del artículo**
  - **Descripción:** La sección `"Resumen técnico"` muestra información escasa y mal aprovechada visualmente. Debe enriquecerse su contenido y mejorar la jerarquía/distribución.
  - **Evidencia visual (Captura 21 / Lote 2 #6):** Bloque `"Resumen técnico"` en tira horizontal estrecha (`Sin fotografía asignada`, `TIPO`, `SKU`, `CÓDIGO BARRAS`, `CATEGORÍA`, `UNIDAD BASE`, `MÍNIMO / PAR`) dejando más de la mitad derecha del card completamente vacía.
  - **Repo:** `magatzem`.

---

## Dependencias y Agrupaciones Sugeridas (para planificación futura)

1. **Autenticación y Sesión:** `F01` + `F02` (coordinar `magatzem-api` y `magatzem`).
2. **Motor de Input / Texto Nativo GPUI:** `F06` + `F07` + `F11` + `F12`.
3. **Conteo Rápido y Caducables:** `F03` + `F18`.
4. **Sistema de UI, Modales, Formularios, Terminología y Toasts:** `F04` + `F05` + `F17` + `F10` + `F16` + `F23` + `F24` + `F25` + `F26` + `F27` + `F28`.
5. **Paginación Global de Tablas:** `F22`.
6. **Modelo Jerárquico de Almacén / Ubicaciones:** `F08` (impacta `magatzem-api` + `magatzem`).
7. **Flujos Logísticos (Reposición y Recepción):** `F09` + `F19` + `F21`.
8. **Incidencias (Trazabilidad, idioma y resolución):** `F13` + `F20` (`magatzem-api` + `magatzem`).
9. **Ficha de Artículo y Traslados:** `F29` + `F30` + `F31`.
10. **Limpieza de Vistas Específicas:** `F14` (Analítica) y `F15` (Administración de usuarios).

---

## Próximos reportes (`F32+`)

*(Reservado para los siguientes bugs, errores críticos y mejoras que envíe el usuario antes de iniciar los planes de corrección.)*
