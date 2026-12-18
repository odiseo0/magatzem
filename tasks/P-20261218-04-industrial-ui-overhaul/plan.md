# P-20261218-04: Lavado de Cara Completo de la UI — Señalética Industrial

**Status:** Completed (Approved & Verified — 2026-12-18)
**Created:** 2026-12-18
**Updated:** 2026-12-18
**Task list:** [todo.md](todo.md)
**Planes previos relacionados:** [P-20261218-03-desktop-ops-workflows](../P-20261218-03-desktop-ops-workflows/plan.md) (`Completed`)

## Overview
Renovar por completo la interfaz de usuario de `magatzem` (`magatzem-ui` y `magatzem-desktop`) con una estética minimalista de **señalética industrial** inspirada en *Label Vectors*, *Zero Signal* y *Orion N5 / ID350*, y la ergonomía simple de **Linear, Attio, BoxHero y Sortly**:
- Tema **Claro por defecto** («Etiqueta Técnica») + **Oscuro conmutable** («Orion N5 / Carbón Industrial») vía `gpui::Global` (`AppTheme`), con primarios blanco/negro y **Naranja Señalética** como acento único.
- Tipografía industrial embebida (**Barlow** para títulos/KPIs + **IBM Plex Sans** para UI/tablas/datos con `tnum`), estrictamente en escala 4-en-4 (`12, 16, 20, 24, 28, 32 px`).
- Iconografía **Phosphor Icons** (`@phosphor-icons/core`, MIT) servida vía `gpui::svg().data(...)` con enum tipado `IconName`.
- Sidebar lateral colapsable agrupado por flujo operativo y librería cerrada de componentes reutilizables en `crates/magatzem-ui/src/components/`.

## Source of Truth
- [DESIGN.md](../../DESIGN.md)
- [DESIGN-RULES.md](../../DESIGN-RULES.md)
- [laws-of-ux](../../.agents/skills/laws-of-ux/SKILL.md)
- [gpui-rust](../../.agents/skills/gpui-rust/SKILL.md)

## Architecture Decisions
- **Crate owner:** `magatzem-ui` posee `assets/`, `fonts.rs`, `icons.rs`, `theme.rs`, `components/`, `navigation.rs` y todas las vistas; `magatzem-desktop` registra fuentes, inicializa `AppTheme` global y coordina el sidebar en `shell.rs`. `magatzem-core`, `magatzem-storage` y `magatzem-sync` no se modifican y mantienen aislamiento total de GPUI.
- **Offline & sync:** La carga de fuentes e iconos usa `include_bytes!` (cero red, cero I/O en hilo UI). La sincronización normal permanece silenciosa; `AppSection::Review` solo aparece en el sidebar cuando `pending_review_total > 0`.
- **Two-repo boundary:** No toca `magatzem-api` ni `contracts/api-v1/`.

## Dependency Order
`T01 (Docs) -> T02 (Assets) -> T03 (Fonts/Icons/Theme) -> T04 (Components) -> T05 (Sidebar & Desktop Shell) -> T06..T09 (Vistas A-D) -> T10 (Tests) -> T11..T13 (Auditoría, Correcciones y Cierre)`

## Task List
### Phase 1: Documentación, Assets y Motor de Diseño
- [x] T01: Documentar DESIGN.md, limpiar DESIGN-RULES.md y registrar plan
- [x] T02: Descargar y vendorear fuentes Barlow/IBM Plex Sans e iconos Phosphor SVG
- [x] T03: Implementar fonts.rs, icons.rs y theme.rs (Light/Dark + Global AppTheme)
- [x] T04: Construir librería de componentes reutilizables en magatzem-ui/src/components/

### C01: Base visual compilando y verificada
- [x] `cargo test -p magatzem-ui --lib` verifica fuentes, iconos y tokens de tema

### Phase 2: Sidebar y Vistas Principales
- [x] T05: Implementar sidebar colapsable en navigation.rs y conectar main.rs/shell.rs
- [x] T06: Refactorizar Tablero Diario, review_panel.rs y lib.rs (Bloque A)
- [x] T07: Refactorizar Catálogo y Ficha de Artículo (Bloque B)

### C02: Navegación y flujo principal operativos
- [x] Tests existentes de dashboard, catálogo y navegación pasan

### Phase 3: Vistas Operativas, Analítica, Admin y Cierre
- [x] T08: Refactorizar Conteo Rápido, Reposición y Recepción (Bloque C)
- [x] T09: Refactorizar Incidencias, Analítica y Administración (Bloque D)
- [x] T10: Añadir tests de UI/tema/sidebar y validar suite completa + Clippy

### C03: Validación final del workspace
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` en 0

### Phase 4: Auditoría, Corrección de Bugs y Cierre de Consistencia
- [x] T11: Auditoría post-rediseño (WCAG AA `#D43D0A`, hover/disabled, `flex_shrink_0`, sidebar/«Por revisar», banners semánticos, vistas A–D)
- [x] T12: Correcciones de segunda pasada (`infer_feedback_tone` sin falsos positivos, `.flex_shrink_0()` completo en scroll containers, Von Restorff en `RestockView`, `stop_propagation` y guardias de teclado `Ctrl/Alt`, overflow/`min_w_0`/`tabular_nums`/`line_height`, copy limpio sin jerga de sync, limpieza de `banner_bg`/`banner_border`, botones cancelar edición y `disabled` por permisos)
- [x] T13: Re-revisión final, pruebas de regresión y cierre de cabos sueltos

### C04: Cierre definitivo tras segunda revisión
- [x] `cargo test --workspace --locked` y `cargo clippy --workspace --all-targets -- -D warnings` en 0 y re-auditoría final limpia

## Risks and Mitigations
| Risk | Impact | Mitigation |
|---|---|---|
| Cambios de layout o visibilidad de `AppSection::Review` en tests existentes | Medio | Preservar todos los `debug_selector`, `status_badge`, `tabular_nums` y validar tests en cada bloque |
| Tamaño/rendimiento de `include_bytes!` para fuentes e iconos | Bajo | Curar ~40 iconos (~30 KB) y 8 TTFs estándar (~1 MB total) |
| SVG `currentColor` en `gpui 0.3.0` | Medio | Verificar en `#[gpui::test]` que `.text_color(...)` siempre se aplica en el componente `Icon` |

## Open Questions
- None
