# Magatzem — Sistema de Diseño «Señalética Industrial»

`DESIGN.md` es la fuente de verdad visual y de componentes para `magatzem` (Rust + GPUI `=0.3.0`). Complementa las reglas operativas de [DESIGN-RULES.md](DESIGN-RULES.md) y los principios de [laws-of-ux](.agents/skills/laws-of-ux/SKILL.md).

## 1. Personalidad y Principios

- **Estética de señalética industrial:** Inspirada en etiquetas de carga (*Label Vectors*), paneles de telemetría (*Orion N5*) y tableros operativos minimalistas (**Linear, Attio, BoxHero, Sortly**).
- **Alta densidad con calma visual:** Listas y tablas separadas por divisores de `1 px` en lugar de tarjetas redondeadas repetidas (`DESIGN-RULES.md` #16). Cero gradientes, cero sombras difusas, cero emojis.
- **El naranja como señal única (Efecto Von Restorff):** Blanco y negro/carbón estructuran el 95 % de la interfaz. El **Naranja Señalética** se reserva exclusivamente para la acción primaria de pantalla, el foco activo (teclado/escáner HID), el indicador de sección activa y alertas prioritarias. Acciones repetitivas por fila como `+1` usan alto contraste neutro (tinta negra sobre papel claro o blanco sobre carbón oscuro).
- **Sincronización silenciosa:** El trabajo offline y los reintentos en segundo plano no muestran avisos ni badges de estado de red. Los conflictos reales aparecen junto al dato y en «Por revisar» (visible únicamente cuando `pending_review_total > 0`).
- **Nunca color solo:** Toda señal de estado combina icono Phosphor + etiqueta explícita + contraste suficiente.

---

## 2. Paleta de Color

### 2.1 Tema Claro (por defecto — «Etiqueta Técnica»)
| Token | Hex | Uso |
|---|---|---|
| `app_bg` | `#F4F4F1` | Fondo raíz de la ventana (papel técnico mate) |
| `sidebar_bg` | `#EAEAE4` | Rail lateral de navegación |
| `surface_bg` | `#FFFFFF` | Superficie de paneles, tablas e inputs |
| `elevated_bg` | `#EFEFEA` | Cabeceras de tabla, botones secundarios y hover |
| `border_subtle` | `#D6D6CE` | Hairlines `1 px` y divisores de filas |
| `border_strong` | `#111111` | Marcos de alto contraste y placas técnicas |
| `border_active` | `#D43D0A` | Foco de teclado, input activo y selección |
| `text_primary` | `#111111` | Títulos, nombres, cantidades principales |
| `text_secondary` | `#40403C` | Texto de apoyo legible y etiquetas de campo |
| `text_muted` | `#63635E` | Metadatos (`SKU · Ubicación`), cabeceras de grupo (contraste ≥ 4.5:1) |
| `accent_bg` / `accent_fg` | `#D43D0A` / `#FFFFFF` | CTA primario, marca activa, alerta crítica focal (contraste AA ≥ 4.5:1) |
| `accent_hover_bg` | `#B83307` | Hover de botón primario (`Primary`) manteniendo contraste AA |
| `accent_soft_bg` / `accent_soft_fg` | `#FDEEE7` / `#B83608` | Fondo sutil de estado/selección naranja |
| `ink_btn_bg` / `ink_btn_fg` | `#111111` / `#FFFFFF` | Botón de alto contraste neutro (`+1` repetitivo, chip activo) |
| `ink_hover_bg` | `#2B2B28` | Hover de botón neutro de alto contraste (`Ink`) |
| `critical_bg` / `critical_fg` / `critical_border` | `#FDECEC` / `#B42318` / `#D92D20` | Agotado, lote vencido, error crítico |
| `critical_hover_bg` | `#FAD6D6` | Hover de botón destructivo (`Danger`) |
| `warning_bg` / `warning_fg` / `warning_border` | `#FEF3E6` / `#B54708` / `#E64810` | Bajo mínimo, por vencer ≤30 d, conflicto pendiente |
| `ok_bg` / `ok_fg` / `ok_border` | `#ECF5EE` / `#1F5C38` / `#3E7D55` | En orden, operación confirmada |

### 2.2 Tema Oscuro (conmutable desde sidebar — «Orion N5 / Carbón Industrial»)
| Token | Hex | Uso |
|---|---|---|
| `app_bg` | `#111111` | Fondo raíz carbón |
| `sidebar_bg` | `#161615` | Rail lateral de navegación |
| `surface_bg` | `#191918` | Superficie de paneles y tablas |
| `elevated_bg` | `#232321` | Cabeceras de tabla, botones secundarios y hover |
| `border_subtle` | `#2E2E2B` | Hairlines `1 px` |
| `border_strong` | `#E5E5E0` | Marcos estructurales de alto contraste |
| `border_active` | `#FF5A1F` | Foco de teclado, input activo y selección |
| `text_primary` | `#F5F5F2` | Títulos, nombres, cantidades principales |
| `text_secondary` | `#C7C7C1` | Texto de apoyo y etiquetas de formulario |
| `text_muted` | `#9A9A93` | Metadatos y micro-cabeceras |
| `accent_bg` / `accent_fg` | `#FF5A1F` / `#111111` | CTA primario, marca activa |
| `accent_hover_bg` | `#E64B12` | Hover de botón primario (`Primary`) en modo oscuro |
| `accent_soft_bg` / `accent_soft_fg` | `#33190E` / `#FF8A5C` | Fondo sutil de estado naranja |
| `ink_btn_bg` / `ink_btn_fg` | `#F5F5F2` / `#111111` | Botón de alto contraste neutro (`+1` repetitivo, chip activo) |
| `ink_hover_bg` | `#DFDFD8` | Hover de botón neutro de alto contraste (`Ink`) |
| `critical_bg` / `critical_fg` / `critical_border` | `#331616` / `#FCA5A5` / `#DC2626` | Agotado, lote vencido, error crítico |
| `critical_hover_bg` | `#451C1C` | Hover de botón destructivo (`Danger`) |
| `warning_bg` / `warning_fg` / `warning_border` | `#332010` / `#FDBA74` / `#F97316` | Bajo mínimo, por vencer ≤30 d, conflicto pendiente |
| `ok_bg` / `ok_fg` / `ok_border` | `#14291E` / `#86EFAC` / `#2E7D4F` | En orden, confirmación |

---

## 3. Tipografía y Escala 4-en-4

Fuentes locales embebidas en `crates/magatzem-ui/assets/fonts/` (licencia SIL OFL, registradas con `TextSystem::add_fonts`):
- **Display (`FONT_DISPLAY` = `"Barlow"`):** Pesos `400`, `500`, `600`, `700`. Títulos de página, encabezados de sección, nombres de almacén y cifras KPI.
- **UI y Datos (`FONT_UI` = `"IBM Plex Sans"`):** Pesos `400`, `500`, `600`, `700`. Navegación, tablas, formularios, etiquetas, SKU, lotes y lectura.
- **Numerales tabulares:** Todas las cantidades, deltas, umbrales (`Mín`/`Par`), fechas, importes, contadores y precios usan OpenType `tnum` (`tabular_nums()`).

### Escala estricta (múltiplos de 4, mínimo 12 px)
Prohibido usar tamaños intermedios (`14 px` / `.text_sm()`, `18 px` / `.text_lg()`) o inferiores a `12 px`.

| Rol | Tamaño | Line height | Familia | Uso |
|---|---|---|---|---|
| `TYPE_CAPTION` | `12 px` | `20 px` (apoyo `~1.67`) / `16 px` (badges y controles) | `IBM Plex Sans` | Etiquetas de tabla, metadatos, badges, chips, captions |
| `TYPE_BODY` | `16 px` | `24 px` (`1.50`) | `IBM Plex Sans` | Lectura, nombres de artículo en filas, inputs, mensajes |
| `TYPE_SUBHEADING` | `20 px` | `24 px` (`1.20`) | `Barlow` | Subtítulos de sección, cantidades principales en filas |
| `TYPE_TITLE` | `24 px` | `28 px` (`1.17`) | `Barlow` | Título principal de cada vista (`PageHeader`) |
| `TYPE_KPI` | `28 px` | `32 px` (`1.14`) | `Barlow` | Cifras protagonistas en `KpiTile` (`tabular_nums()`) |
| `TYPE_DISPLAY` | `32 px` | `36 px` (`1.12`) | `Barlow` | Hero numérico o estado destacado |

- **Longitud de lectura:** Textos explicativos, avisos y estados vacíos restringidos a `max_w(px(520.0))` (~45–75 caracteres).

---

## 4. Geometría, Radios y Espaciado

- **Base `4 px`:** `4, 8, 12, 16, 20, 24, 32 px`.
- **Radios consistentes:**
  - `RADIUS_TAG = 2.0 px` (`.rounded_xs()`): badges de estado, placas técnicas (`SKU`, `PROPIETARIO`), contadores.
  - `RADIUS_CONTROL = 4.0 px` (`.rounded_sm()`): botones, inputs, chips de filtro, ítems de sidebar, pestañas segmentadas.
  - `RADIUS_PANEL = 6.0 px` (`.rounded_md()`): contenedores de tabla (`TableShell`), paneles de sección (`SectionPanel`), banners.
- **Targets táctiles/clic (Ley de Fitts):** mínimo `QUICK_ACTION_MIN_PX = 36.0 px` en botones `-1`/`+1`, acciones de tabla, pestañas e ítems de navegación.

---

## 5. Iconografía (Phosphor Icons)

- **Única librería:** `@phosphor-icons/core` (licencia MIT), vendoreada en `crates/magatzem-ui/assets/icons/phosphor/{regular,bold}/`.
- **Pesos permitidos:** `Regular` (general, navegación inactiva, tablas) y `Bold` (navegación activa, énfasis de estado o botón primario).
- **Renderizado:** `gpui::svg().data(...)` mediante `icons::icon(...)` / `icons::icon_weighted(...)`, tintado siempre con `.text_color(...)`.

---

## 6. Arquitectura de Navegación y Componentes (`crates/magatzem-ui/src/components/`)

### 6.1 Sidebar Lateral Colapsable (`navigation.rs`)
- Ancho: `224 px` expandido, `60 px` colapsado.
- 3 grupos operativos (Ley de Hick + Posición Serial):
  1. **OPERACIÓN:** `Tablero`, `Catálogo`, `Conteo Rápido`
  2. **LOGÍSTICA:** `Reposición`, `Recepción`, `Incidencias`
  3. **SISTEMA:** `Analítica`, `Administración`, `Por revisar` *(visible únicamente cuando `pending_review_total > 0`)*
- Indicador activo: barra lateral izquierda de `3 px` en naranja señalética + icono `Bold` + texto `SemiBold`.
- Pie fijo: conmutador de tema (`Claro` / `Oscuro`) y colapso de rail (`SidebarSimple`).

### 6.2 Catálogo de Componentes Reutilizables
- `button.rs`: `ButtonVariant::{Primary, Ink, Secondary, Ghost, Danger}`, `ButtonSize::{Sm, Md}`, `render_button`, `render_stepper_button`.
- `badge.rs`: `StatusTone::{Critical, Warning, Ok, Neutral, Accent}`, `render_status_badge`, `render_tech_tag`, `render_count_pill`.
- `kpi.rs`: `render_kpi_tile` (franja de alerta `3 px`, etiqueta uppercase + icono Phosphor, cifra `Barlow 28 px` `tabular_nums()`).
- `input.rs`: `render_search_bar` (icono lupa, indicador HID escáner, limpiar), `render_text_field`.
- `filter_bar.rs`: `render_filter_chip`, `render_segmented_tab`.
- `panel.rs`: `render_page_header`, `render_section_panel`, `render_section_panel_flush`, `render_table_shell`, `render_table_header`, `render_banner`, `render_feedback_banner`, `infer_feedback_tone`, `render_empty_state`, `render_empty_state_with_action`.

---

## 7. Leyes UX Aplicadas (`laws-of-ux`)

- **Ley de Fitts:** Botones `-1` / `+1`, acciones de tabla e ítems de barra lateral ≥ `36 px` de altura; CTA principal agrupado en esquina derecha de cabecera o formulario.
- **Efecto Von Restorff:** El naranja señalética destaca exclusivamente foco activo, CTA primario e incidencias críticas; el resto permanece en blanco/negro/gris técnico.
- **Ley de Hick y Posición Serial:** Navegación agrupada por momento operativo; «Tablero» primero, «Administración»/«Por revisar» al final; formularios adaptativos por `item_kind`.
- **Ley de Jakob y Proximidad:** Sidebar izquierdo familiar (Linear/Attio), búsqueda arriba del listado, métricas comparables juntas (`Stock`, `Mín`, `Par`) con `tabular_nums()`.
- **Umbral de Doherty:** Respuesta optimista local inmediata (`< 100 ms`) en `-1` / `+1` y lectura HID sin bloquear el hilo de UI.
